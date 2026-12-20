// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! What stands for the system's calls on Windows, as `miri.rs` does under Miri. Linux gives a mapping made with
//! `MAP_NORESERVE` its pages as they are first touched, and charges nothing for the rest; a heap is reserved far larger
//! than a check ever fills. So `mmap` only reserves, with no access, and notes the range in `lazy`: a vectored handler
//! there commits the 64 KiB around the first access to it. What a reset gives back is let go as pages, which read as zero
//! again as they are touched, as they do on Linux. So a node that has ended reads as zero too, and a read of it is seen.
use std::ffi::c_void;

/// What `VirtualAlloc` asks for, and what `VirtualFree` may do: commit pages, reserve an address range, let pages go, or
/// let a reservation go.
const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const DECOMMIT: u32 = 0x4000;
const RELEASE: u32 = 0x8000;
/// What `VirtualQuery` calls pages that are committed, and pages that lie in no reservation.
const FILLED: u32 = 0x1000;
const FREE: u32 = 0x1_0000;
const NOACCESS: u32 = 0x01;
const READWRITE: u32 = 0x04;
/// The page, as everywhere on Windows.
const PAGE: usize = 4096;
/// The least a reservation is long, the granularity at which Windows places one.
const LEAST: usize = 1 << 16;

// SAFETY: the three calls take and return addresses, sizes and flags alone, and write no memory of ours but `Pages`.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: *mut c_void, len: usize, how: u32, access: u32) -> *mut c_void;
    fn VirtualFree(at: *mut c_void, len: usize, how: u32) -> i32;
    fn VirtualQuery(at: *const c_void, pages: *mut Pages, len: usize) -> usize;
}

// SAFETY: the three calls take a handle, bytes and sizes, write to the error output and `written` alone, and the last
// ends the process that calls it.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(which: u32) -> *mut c_void;
    fn WriteFile(file: *mut c_void, bytes: *const u8, len: usize, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn TerminateProcess(process: *mut c_void, status: u32) -> i32;
}

/// What `VirtualQuery` says of the pages that lie as its address does.
#[derive(Default)]
#[repr(C)]
struct Pages {
    base: *mut c_void,
    allocation: *mut c_void,
    protect: u32,
    partition: u16,
    spare: u16,
    len: usize,
    state: u32,
    access: u32,
    kind: u32,
}

/// The reservations whose pages are committed as they are first touched.
mod lazy {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    /// How many reservations are remembered. One that finds no place is committed at once instead.
    const MOST: usize = 64;
    /// What is committed at a time, the granularity at which Windows places a reservation.
    const CHUNK: usize = 1 << 16;
    const COMMIT: u32 = 0x1000;
    const READWRITE: u32 = 0x04;

    /// Of each reservation its base and its end: `[2 * k]` and `[2 * k + 1]`. A free place has end 0, and `note`
    /// writes the base before the end, so `touch`, which reads the end first, never pairs one reservation's end
    /// with another's base.
    static SPANS: [AtomicUsize; 2 * MOST] = {
        #[allow(clippy::declare_interior_mutable_const)]
        const UNSET: AtomicUsize = AtomicUsize::new(0);
        [UNSET; 2 * MOST]
    };
    static PLACES: Mutex<()> = Mutex::new(());
    /// Whether the handler stands.
    static HANDLER: AtomicBool = AtomicBool::new(false);

    /// What the system says of an exception, as far as `touch` reads it.
    #[repr(C)]
    struct Record {
        code: u32,
        flags: u32,
        chain: *mut c_void,
        address: *mut c_void,
        count: u32,
        spare: u32,
        information: [usize; 15],
    }

    /// What a vectored handler is given: the record, and the registers of the thread that faulted.
    #[repr(C)]
    struct Pointers {
        record: *const Record,
        registers: *mut c_void,
    }

    // SAFETY: the calls take and return addresses, sizes, flags and a handler of this module, and write no memory of
    // ours but the `Pages` they are given.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *mut c_void, len: usize, how: u32, access: u32) -> *mut c_void;
        fn AddVectoredExceptionHandler(
            first: u32,
            handler: unsafe extern "system" fn(*mut c_void) -> i32,
        ) -> *mut c_void;
    }

    /// Commits the 64 KiB of a reservation of ours that a read or a write touched, and lets the access run again.
    /// Every other exception goes on to the next handler. It allocates nothing, holds no lock, and touches
    /// `SPANS` alone.
    unsafe extern "system" fn touch(given: *mut c_void) -> i32 {
        /// An access to memory that is not there to be accessed, as a page that is reserved and not committed is.
        const VIOLATION: u32 = 0xC0000005;
        /// An access that would run code there. The pages of a reservation hold data.
        const EXECUTE: usize = 8;
        /// The access is answered: it runs again.
        const AGAIN: i32 = -1;
        const SEARCH: i32 = 0;
        // SAFETY: the system gives a pointer to its own two pointers.
        let said = unsafe { (*given.cast::<Pointers>()).record };
        // SAFETY: `said` points to the system's record of the exception.
        let record = unsafe { &*said };
        if record.code != VIOLATION || record.count < 2 || record.information[0] == EXECUTE {
            return SEARCH;
        }
        let at = record.information[1];
        for k in 0..MOST {
            let end = SPANS[2 * k + 1].load(Ordering::Acquire);
            let base = SPANS[2 * k].load(Ordering::Acquire);
            if end == 0 || at < base || at >= end {
                continue;
            }
            let from = at & !(CHUNK - 1);
            // SAFETY: the pages lie in a reservation that `note` made for this file, and committing them changes no
            // other memory. The system may refuse, and then the check is at its end.
            let done = !unsafe {
                VirtualAlloc(from as *mut c_void, CHUNK.min(end - from), COMMIT, READWRITE)
            }
            .is_null();
            if !done {
                // SAFETY: it writes a line to the error output and ends the process; it returns to nothing.
                unsafe { super::refused() };
            }
            return AGAIN;
        }
        SEARCH
    }

    /// Notes the reservation `[base, end)`, whose pages are to be committed as they are touched. Whether it stands:
    /// the handler could not be installed, or every place is taken.
    pub fn note(base: usize, end: usize) -> bool {
        if !HANDLER.load(Ordering::Acquire) {
            // SAFETY: it installs `touch`, which commits pages of the reservations noted here and does nothing else.
            let stood = !unsafe { AddVectoredExceptionHandler(1, touch) }.is_null();
            HANDLER.store(stood, Ordering::Release);
            if !stood {
                return false;
            }
        }
        let Ok(_held) = PLACES.lock() else {
            return false;
        };
        (0..MOST).any(|k| {
            if SPANS[2 * k + 1].load(Ordering::Relaxed) != 0 {
                return false;
            }
            SPANS[2 * k].store(base, Ordering::Relaxed);
            SPANS[2 * k + 1].store(end, Ordering::Release);
            true
        })
    }

    /// Whether `[at, end)` lies whole in a reservation of ours.
    pub fn holds(at: usize, end: usize) -> bool {
        (0..MOST).any(|k| {
            let till = SPANS[2 * k + 1].load(Ordering::Acquire);
            let base = SPANS[2 * k].load(Ordering::Acquire);
            till != 0 && base <= at && end <= till
        })
    }

    /// Where the reservation of ours that begins at `base` ends: 0 where none does.
    pub fn till_of(base: usize) -> usize {
        (0..MOST)
            .filter(|k| SPANS[2 * k].load(Ordering::Acquire) == base)
            .map(|k| SPANS[2 * k + 1].load(Ordering::Acquire))
            .find(|till| *till != 0)
            .unwrap_or(0)
    }

    /// Forgets the reservation that begins at `base`, once its pages are given back whole: an access there is no longer
    /// ours. No other is touched, whatever lies around it.
    pub fn gone(base: usize) {
        let Ok(_held) = PLACES.lock() else {
            return;
        };
        (0..MOST)
            .filter(|k| SPANS[2 * k].load(Ordering::Relaxed) == base)
            .for_each(|k| SPANS[2 * k + 1].store(0, Ordering::Release));
    }
}

/// Says that a page of a reservation could not be had, and ends the process as a check does that met its limit: with
/// the status 3. Nothing is allocated, and no lock of this process is taken.
unsafe fn refused() {
    /// What `GetStdHandle` names the error output by.
    const ERRORS: u32 = -12i32 as u32;
    const SAID: &[u8] = b"antt: the system would not commit a page of its memory, and the check cannot go on\n";
    let mut written = 0u32;
    // SAFETY: the handle is the system's, the bytes are `SAID`'s, and there is room for a `u32`.
    unsafe {
        WriteFile(GetStdHandle(ERRORS), SAID.as_ptr(), SAID.len(), &mut written, std::ptr::null_mut());
    }
    // SAFETY: -1 names the process itself, which the call ends.
    unsafe { TerminateProcess(-1isize as *mut c_void, 3) };
}

/// Where the reservation that began at `first` and holds `from` ends: at the first page that lies in another, or in none.
unsafe fn end_of(first: usize, from: usize) -> usize {
    let mut pages = Pages::default();
    let mut at = from;
    // SAFETY: it writes `pages` alone.
    while unsafe { VirtualQuery(at as *const c_void, &mut pages, size_of::<Pages>()) } != 0
        && pages.state != FREE
        && pages.allocation as usize == first
    {
        at = pages.base as usize + pages.len;
    }
    at
}

/// Fresh memory at that address, or anywhere if it is 0. It replaces no mapping. At an address it lies either in no
/// reservation, or in one in which the caller grows a heap of its own.
pub unsafe fn mmap(at: usize, len: usize, _prot: i32, _flags: i32, _fd: i32, _offset: i64) -> usize {
    if at != 0 {
        if lazy::holds(at, at + len) {
            return at;
        }
        let mut pages = Pages::default();
        // SAFETY: it writes `pages` alone.
        let asked = unsafe { VirtualQuery(at as *const c_void, &mut pages, size_of::<Pages>()) };
        if asked != 0 && pages.state != FREE {
            // SAFETY: the pages lie in a reservation that is there already, as the caller says: committing them changes
            // no other memory, and the system may refuse.
            return if unsafe { VirtualAlloc(at as *mut c_void, len, COMMIT, READWRITE) }.is_null() {
                usize::MAX
            } else {
                at
            };
        }
    }
    // SAFETY: where nothing lies, a fresh reservation replaces none, and the system chooses the address if `at` is 0. Where
    // the caller names an address, the system refuses it if anything is reserved there, and gives it as asked: the heaps
    // begin on a multiple of 64 KiB.
    let base = unsafe { VirtualAlloc(at as *mut c_void, len, RESERVE, NOACCESS) };
    if base.is_null() || (at != 0 && base as usize != at) {
        // SAFETY: it was made just now, if at all, and nothing holds it.
        unsafe { VirtualFree(base, 0, RELEASE) };
        return usize::MAX;
    }
    // A heap that finds no place in `lazy` is committed whole, as under Miri: correct, and it charges what it asked for.
    if !lazy::note(base as usize, base as usize + len) {
        // SAFETY: the pages lie in the reservation made just above, and committing them changes no other memory.
        let whole = unsafe { VirtualAlloc(base, len, COMMIT, READWRITE) };
        if whole.is_null() {
            // SAFETY: the reservation was made just above, and nothing else holds it.
            unsafe { VirtualFree(base, 0, RELEASE) };
            return usize::MAX;
        }
    }
    base as usize
}

/// Gives `[at, at + len)` back, as on Linux; what lies outside it stays. A reservation goes whole where its start is
/// given back with all that was asked of it, as `Arena` does when it ends. The end of one, which `reset` gives back,
/// stays reserved for the heap that grows there again: its pages are let go, and read as zero again once touched.
pub unsafe fn munmap(at: usize, len: usize) -> i32 {
    let from = at;
    let end = at.saturating_add(len);
    let mut pages = Pages::default();
    // SAFETY: it writes `pages` alone.
    if unsafe { VirtualQuery(at as *const c_void, &mut pages, size_of::<Pages>()) } == 0 || pages.state == FREE {
        return -1;
    }
    let first = pages.allocation as usize;
    // SAFETY: it writes `pages` alone.
    let till = unsafe { end_of(first, pages.base as usize + pages.len) };
    let asked = lazy::till_of(from);
    if first == from && (if asked == 0 { end + LEAST > till } else { asked <= end }) {
        // SAFETY: `at` is the start of a mapping that `mmap` made, which is given back whole here.
        if unsafe { VirtualFree(at as *mut c_void, 0, RELEASE) } == 0 {
            return -1;
        }
        lazy::gone(from);
    } else {
        // SAFETY: the pages lie in a reservation that `mmap` made, which is let go here as far as the caller names.
        if unsafe { VirtualFree(at as *mut c_void, len.min(till - from), DECOMMIT) } == 0 {
            return -1;
        }
    }
    0
}

/// `advice` 4 is Linux's `MADV_DONTNEED`: the whole pages are to read as zero. Those of a reservation of `lazy`'s are
/// let go, and come back as they are touched; the others are written over. The other advice is a hint for large pages.
pub unsafe fn madvise(at: usize, len: usize, advice: i32) -> i32 {
    if advice != 4 {
        return 0;
    }
    let end = (at + len) & !(PAGE - 1);
    let mut page = at.next_multiple_of(PAGE);
    let mut pages = Pages::default();
    while page < end {
        // SAFETY: it writes `pages` alone.
        if unsafe { VirtualQuery(page as *const c_void, &mut pages, size_of::<Pages>()) } == 0 {
            break;
        }
        let till = (pages.base as usize + pages.len).min(end);
        if pages.state == FILLED {
            if lazy::holds(page, till) {
                // SAFETY: pages of a reservation of `lazy`'s, which nothing reads from now on and which is committed
                // again as it is touched.
                unsafe { VirtualFree(page as *mut c_void, till - page, DECOMMIT) };
            } else {
                // SAFETY: each caller names memory that it alone holds and may set to zero.
                unsafe { std::ptr::with_exposed_provenance_mut::<u8>(page).write_bytes(0, till - page) };
            }
        }
        page = till;
    }
    0
}
