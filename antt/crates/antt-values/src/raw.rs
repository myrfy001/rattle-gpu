// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! The one file with `unsafe`: memory that is mapped and committed as it is needed, a machine kept with what it borrows, and a
//! borrow that is lent to it for a call.

use crate::globals::Globals;
use crate::limit::{Limit, limit, stack_address};
use crate::machine::{Machine, Memory};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::Ordering::{Relaxed, Release};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex};

/// Windows has not these: what the system may do is done here. Linux gives a mapping made with `MAP_NORESERVE` its pages
/// as they are first touched, and charges nothing for the rest; the tables of this file reserve tens of GiB of which a
/// check touches little. So `mmap` only reserves, with no access, and notes the range in `lazy`: a vectored handler there
/// commits the 64 KiB around the first access to it. A mapping is asked for at one address only where it grows a mapping of
/// this file's own, so a reservation of `lazy`'s that lies there is taken for ours.
#[cfg(windows)]
mod libc {
    pub use ::libc::{c_int, c_void};
    use std::sync::atomic::Ordering;

    pub const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;
    pub const MAP_PRIVATE: c_int = 0;
    pub const MAP_ANON: c_int = 0;
    pub const MAP_NORESERVE: c_int = 0;
    pub const PROT_READ: c_int = 1;
    pub const PROT_WRITE: c_int = 2;
    pub const MADV_FREE: c_int = 0;
    pub const RLIMIT_AS: c_int = 0;
    pub const RLIMIT_DATA: c_int = 1;
    pub const _SC_PAGESIZE: c_int = 30;
    /// Nothing on Windows limits a process's address space, short of the 128 TiB that it has.
    pub const RLIM_INFINITY: usize = usize::MAX;

    #[repr(C)]
    pub struct rlimit {
        pub rlim_cur: usize,
        pub rlim_max: usize,
    }

    /// What `VirtualAlloc` asks for, and what `VirtualFree` may do: commit pages, reserve an address range, let pages go,
    /// or let a reservation go.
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

    // SAFETY: the three calls take and return addresses, sizes and flags alone, and write no memory of ours but `Pages`.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *mut c_void, len: usize, how: u32, access: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, len: usize, how: u32) -> i32;
        fn VirtualQuery(at: *const c_void, pages: *mut Pages, len: usize) -> usize;
    }

    // SAFETY: the calls take a handle, bytes and sizes, write to the error output and `written` alone, and the last
    // ends the process that calls it; the rest read numbers alone.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn WriteFile(file: *mut c_void, bytes: *const u8, len: usize, written: *mut u32, overlapped: *mut c_void) -> i32;
        fn TerminateProcess(process: *mut c_void, status: u32) -> i32;
        fn GetCurrentThreadId() -> u32;
    }

    /// The reservations whose pages are committed as they are first touched.
    mod lazy {
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Mutex;

        /// Says a line with the numbers in hexadecimal after `head`, when the mappings are told of.
        unsafe fn told(head: &[u8], nums: &[usize]) {
            if super::tracing() {
                // SAFETY: it writes to the error output alone.
                unsafe { super::said(&super::traced(head, nums)) };
            }
        }

        /// How many reservations are remembered. One that finds no place is committed at once instead.
        const MOST: usize = 256;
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
        /// Whether the handler stands. It reads no memory of ours, so it is written before any reservation is noted.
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
            // (the mappings are told of: what was touched lies in no reservation of `lazy`)
            // SAFETY: the system gives the registers of the thread that faulted in its record, and a CONTEXT keeps the
            // stack pointer at 0x98 and the instruction pointer at 0xF8.
            let (stack, here) = unsafe {
                let registers = (*given.cast::<Pointers>()).registers as *const u8;
                (
                    registers.add(0x98).cast::<usize>().read_unaligned(),
                    registers.add(0xF8).cast::<usize>().read_unaligned(),
                )
            };
            // SAFETY: it writes to the error output alone.
            unsafe {
                told(b"lazy: fault", &[at, here, stack, super::tid()]);
                for k in 0..MOST {
                    let end = SPANS[2 * k + 1].load(Ordering::Relaxed);
                    if end != 0 {
                        told(b"lazy: holds", &[SPANS[2 * k].load(Ordering::Relaxed), end]);
                    }
                }
            }
            SEARCH
        }

        /// Notes the reservation `[base, end)`, whose pages are to be committed as they are touched. Whether it stands:
        /// the handler could not be installed, or every place is taken.
        pub fn note(base: usize, end: usize) -> bool {
            let Ok(_held) = PLACES.lock() else {
                // SAFETY: it writes to the error output alone.
                unsafe { told(b"lazy: no lock", &[base, super::tid()]) };
                return false;
            };
            if !HANDLER.load(Ordering::Acquire) {
                // SAFETY: it installs `touch`, which commits pages of the reservations noted here and does nothing else.
                let stood = !unsafe { AddVectoredExceptionHandler(1, touch) }.is_null();
                HANDLER.store(stood, Ordering::Release);
                if !stood {
                    return false;
                }
            }
            let stood = (0..MOST).any(|k| {
                if SPANS[2 * k + 1].load(Ordering::Relaxed) != 0 {
                    return false;
                }
                SPANS[2 * k].store(base, Ordering::Relaxed);
                SPANS[2 * k + 1].store(end, Ordering::Release);
                true
            });
            if !stood {
                // SAFETY: it writes to the error output alone.
                unsafe { told(b"lazy: no place", &[base, super::tid()]) };
            }
            stood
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

        /// Takes `[from, end)` out of what is noted, as `munmap` gives it back: a reservation that lies in it is forgotten,
        /// and one that it cuts is cut to what stays. A reservation cut in the middle leaves its upper part, which is put
        /// in a place of its own; where there is none, that part `[low, high)` is given back, to be committed at once.
        ///
        /// `free` gives the range back to the system, and runs with the lock held, once all of it is taken out of what is
        /// noted: so no thread maps a reservation where the range lies, and notes it, between the two, to have that note
        /// taken out by this one late. What it gives: the upper part, and whether `free` did its work.
        pub fn gone(from: usize, end: usize, free: impl FnOnce() -> bool) -> ((usize, usize), bool) {
            /// Puts a reservation in the free place `k`.
            fn put(k: usize, base: usize, till: usize) {
                SPANS[2 * k].store(base, Ordering::Relaxed);
                SPANS[2 * k + 1].store(till, Ordering::Release);
            }
            let Ok(_held) = PLACES.lock() else {
                // (nothing waits for the lock then, or a panic left it; what is noted stays, and only matters where a
                // reservation of this file's own comes to lie again)
                return ((0, 0), free());
            };
            let mut upper = (0, 0);
            for k in 0..MOST {
                let till = SPANS[2 * k + 1].load(Ordering::Relaxed);
                let base = SPANS[2 * k].load(Ordering::Relaxed);
                if till == 0 || end <= base || till <= from {
                    continue;
                }
                if base < from && till > end {
                    SPANS[2 * k + 1].store(from, Ordering::Release);
                    upper = (0..MOST)
                        .find(|j| SPANS[2 * j + 1].load(Ordering::Relaxed) == 0)
                        .map_or((end, till), |j| {
                            put(j, end, till);
                            (0, 0)
                        });
                } else if base < from {
                    SPANS[2 * k + 1].store(from, Ordering::Release);
                } else if till > end {
                    SPANS[2 * k].store(end, Ordering::Relaxed);
                } else {
                    SPANS[2 * k + 1].store(0, Ordering::Release);
                }
            }
            let freed = free();
            (upper, freed)
        }
    }

    /// What `GetStdHandle` names the error output by.
    const ERRORS: u32 = -12i32 as u32;

    /// Whether the mappings are told of on the error output: so `ANTT_WINDOWS_TRACE` asks, read at the first mapping.
    static TRACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static TRACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

    fn tracing() -> bool {
        TRACE.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Says `text` on the error output at once, if the mappings are told of. Nothing is allocated and no lock of this
    /// process is taken.
    unsafe fn said(text: &[u8]) {
        if !tracing() {
            return;
        }
        let mut written = 0u32;
        // A line ends at its newline: what a fixed line holds past it is not said.
        let len = text.iter().position(|&b| b == b'\n').map_or(text.len(), |at| at + 1);
        // SAFETY: the handle is the system's, the bytes are the caller's, and there is room for a `u32`.
        unsafe {
            WriteFile(GetStdHandle(ERRORS), text.as_ptr(), len, &mut written, std::ptr::null_mut());
        }
    }

    /// A line for `said`, said in one call, so that the lines of two threads do not run into each other's: `head`,
    /// which is at most 15 letters, then each of `nums` (four at most) in hexadecimal, in a field of 16 letters.
    fn traced(head: &[u8], nums: &[usize]) -> [u8; 96] {
        let mut bytes = [b' '; 96];
        bytes[..head.len()].copy_from_slice(head);
        for (k, &n) in nums.iter().enumerate() {
            let mut at = 16 * k + 29;
            let mut shift = 0;
            loop {
                bytes[at] = b"0123456789abcdef"[(n >> shift) & 15];
                shift += 4;
                if (n >> shift) != 0 && at > 16 * k + 16 {
                    at -= 1;
                } else {
                    break;
                }
            }
        }
        bytes[16 * nums.len() + 30] = b'\n';
        bytes
    }

    /// The number of the thread that calls, to tell the lines of one thread from another's.
    fn tid() -> usize {
        // SAFETY: it reads a number of the thread that calls.
        (unsafe { GetCurrentThreadId() }) as usize
    }

    /// Says that a page of a reservation could not be had, and ends the process as a check does that met its limit: with
    /// the status 3. Nothing is allocated, and no lock of this process is taken.
    unsafe fn refused() {
        const SAID: &[u8] = b"antt: the system would not commit a page of its memory, and the check cannot go on\n";
        let mut written = 0u32;
        // SAFETY: the handle is the system's, the bytes are `SAID`'s, and there is room for a `u32`.
        unsafe {
            WriteFile(GetStdHandle(ERRORS), SAID.as_ptr(), SAID.len(), &mut written, std::ptr::null_mut());
        }
        // SAFETY: -1 names the process itself, which the call ends.
        unsafe { TerminateProcess(-1isize as *mut c_void, 3) };
    }

    /// Zeroed, private, readable and writable memory: anywhere, if `at` is null, and else at `at` or nowhere.
    pub unsafe fn mmap(
        at: *mut c_void,
        len: usize,
        _prot: c_int,
        _flags: c_int,
        _fd: c_int,
        _off: i64,
    ) -> *mut c_void {
        let asked = at as usize;
        let till = asked.checked_add(len).expect("a mapping past the address space");
        if TRACED.swap(false, Ordering::Relaxed) {
            TRACE.store(std::env::var_os("ANTT_WINDOWS_TRACE").is_some(), Ordering::Relaxed);
        }
        if asked != 0 && lazy::holds(asked, till) {
            // SAFETY: it writes to the error output alone.
            unsafe { said(&traced(b"map-in", &[asked, till, tid()])) };
            return at;
        }
        // SAFETY: where nothing lies, a fresh reservation replaces none, and the system chooses the address if `at` is 0.
        // Where the caller names an address, the system refuses it if anything is reserved there, as MAP_FIXED_NOREPLACE
        // does, and gives it as asked: the mappings of this file begin on a multiple of 64 KiB or lie one of `lazy`'s.
        let base = unsafe { VirtualAlloc(at, len, RESERVE, NOACCESS) };
        if base.is_null() {
            // SAFETY: it writes to the error output alone.
            unsafe { said(&traced(b"map refused", &[asked, len, tid()])) };
            return MAP_FAILED;
        }
        let from = base as usize;
        // SAFETY: the pages lie in the reservation made just above, and committing them changes no other memory.
        let committed = || unsafe { commit(from, from + len) };
        if (asked != 0 && from != asked)
            || (!lazy::note(from, from + len) && committed().is_null())
        {
            // SAFETY: the reservation was made just above, and nothing else holds it.
            unsafe { VirtualFree(base, 0, RELEASE) };
            return MAP_FAILED;
        }
        // SAFETY: it writes to the error output alone.
        unsafe { said(&traced(b"map", &[from, from + len, tid()])) };
        base
    }

    /// The pages from `from` to `end`, committed at once: `from` if they all were, and else null. This is what Linux's
    /// `MAP_POPULATE` does, and what stands for laziness where `lazy` has no place.
    unsafe fn commit(from: usize, end: usize) -> *mut c_void {
        let mut page = from;
        while page < end {
            let mut pages = Pages::default();
            // SAFETY: it writes `pages` alone.
            if unsafe { VirtualQuery(page as *const c_void, &mut pages, size_of::<Pages>()) } == 0 {
                return std::ptr::null_mut();
            }
            let till = (pages.base as usize + pages.len).min(end);
            // SAFETY: the pages lie in a reservation: one made by `mmap` a moment ago. Committing them changes no other
            // memory, and the pages come zeroed.
            if unsafe { VirtualAlloc(page as *mut c_void, till - page, COMMIT, READWRITE) }.is_null() {
                return std::ptr::null_mut();
            }
            page = till;
        }
        from as *mut c_void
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

    /// Gives `[at, at + len)` back, as on Linux; what lies outside it stays. A reservation goes whole where its start is
    /// given back with all that was asked of it, as each caller does that names its start. The rest of a reservation
    /// stays: its pages are let go, and read as zero again once touched.
    pub unsafe fn munmap(at: *mut c_void, len: usize) -> c_int {
        let from = at as usize;
        let end = from.saturating_add(len);
        let mut pages = Pages::default();
        // SAFETY: it writes `pages` alone.
        if unsafe { VirtualQuery(at, &mut pages, size_of::<Pages>()) } == 0 || pages.state == FREE {
            return -1;
        }
        let first = pages.allocation as usize;
        // SAFETY: it writes `pages` alone.
        let till = unsafe { end_of(first, pages.base as usize + pages.len) };
        let asked = lazy::till_of(from);
        let whole = first == from && (if asked == 0 { end + LEAST > till } else { asked <= end });
        // SAFETY: the pages lie in a mapping that `mmap` made, which is let go here as far as the caller names. It is let
        // go once what is noted of it is taken out, and before any other thread may map where it lay: `gone` holds its
        // lock over both.
        let ((low, high), done) = lazy::gone(from, if whole { till } else { end }, || {
            // SAFETY: the pages lie in a mapping that `mmap` made, which is let go here as far as the caller names.
            let done = unsafe {
                if whole {
                    VirtualFree(at, 0, RELEASE)
                } else {
                    VirtualFree(at, len.min(till - from), DECOMMIT)
                }
            };
            done != 0
        });
        if !done {
            return -1;
        }
        // SAFETY: it writes to the error output alone.
        unsafe { said(&traced(if whole { b"unmap whole" } else { b"unmap part" }, &[from, end, till, tid()])) };
        if low < high {
            // SAFETY: the pages lie in the reservation that stays, and committing them changes no other memory.
            unsafe { commit(low, high) };
        }
        0
    }

    /// Linux lets the whole pages of the range go, and they read as zero when they come back. Those of a reservation of
    /// `lazy`'s are let go indeed, and come back as they are touched; the others are written over with zeros, which is
    /// as much as a caller that lets pages go allows.
    pub unsafe fn madvise(at: *mut c_void, len: usize, _how: c_int) -> c_int {
        let end = (at as usize).saturating_add(len) & !(PAGE - 1);
        let mut page = ((at as usize) + PAGE - 1) & !(PAGE - 1);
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
                    // SAFETY: it writes to the error output alone.
                    unsafe { said(&traced(b"let go", &[page, till, tid()])) };
                } else {
                    // SAFETY: the caller names memory that it alone holds and may set to zero.
                    unsafe { std::ptr::with_exposed_provenance_mut::<u8>(page).write_bytes(0, till - page) };
                }
            }
            page = till;
        }
        0
    }

    pub unsafe fn getrlimit(_of: c_int, limit: *mut rlimit) -> c_int {
        // SAFETY: it writes to `limit` alone, as the caller promises there is room for.
        unsafe { (*limit).rlim_cur = RLIM_INFINITY };
        0
    }

    /// The page size, which is 4 KiB on every Windows that this builds for.
    pub unsafe fn sysconf(_name: c_int) -> i64 {
        4096
    }
}

/// The bytes that the process may map: of address space, or of data if that is less.
pub fn address_space() -> usize {
    let most = [libc::RLIMIT_AS, libc::RLIMIT_DATA].map(|of| {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: it writes to `limit` alone.
        unsafe { libc::getrlimit(of, &mut limit) };
        limit.rlim_cur as usize
    });
    most[0].min(most[1])
}

/// Whether the process may map less than 64 TiB.
fn is_short() -> bool {
    (address_space() as u64) < 1 << 46
}

/// One of 2,048 addresses that lie 32 GiB apart. None at 32 bits.
fn roomy(k: usize) -> Option<usize> {
    usize::try_from((1u64 << 45) + ((k as u64 % 2048) << 35)).ok()
}

/// What Linux alone offers: a mapping at one address or none, pages that read as zero once they are given back, and
/// pages asked for ahead.
#[cfg(all(target_os = "linux", not(antt_any_unix)))]
mod os {
    pub const THERE: i32 = libc::MAP_FIXED_NOREPLACE;
    pub const ZEROED: Option<i32> = Some(libc::MADV_DONTNEED);
    pub const AHEAD: Option<i32> = Some(libc::MADV_POPULATE_WRITE);
}

#[cfg(not(all(target_os = "linux", not(antt_any_unix))))]
mod os {
    pub const THERE: i32 = 0;
    pub const ZEROED: Option<i32> = None;
    pub const AHEAD: Option<i32> = None;
}

/// Zeroed address space for `len` values of `T`, if there is so much.
fn reserve<T>(len: usize) -> Option<*mut T> {
    map(0, len.checked_mul(size_of::<T>())?).map(<*mut u8>::cast)
}

/// The same in bytes, at the address `at` and nowhere else, unless that is 0.
fn map(at: usize, bytes: usize) -> Option<*mut u8> {
    let there = if at == 0 { 0 } else { os::THERE };
    let flags = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE | there;
    let hint = std::ptr::without_provenance_mut(at);
    // SAFETY: a fresh anonymous mapping aliases nothing, and this one replaces none.
    let p = unsafe {
        libc::mmap(
            hint,
            bytes,
            libc::PROT_READ | libc::PROT_WRITE,
            flags,
            -1,
            0,
        )
    };
    if p != libc::MAP_FAILED && at != 0 && p != hint {
        // SAFETY: it was made just now, by a system that took the address for a hint.
        unsafe { libc::munmap(p, bytes) };
        return None;
    }
    (p != libc::MAP_FAILED).then_some(p.cast())
}

/// What threads write, on cache lines of its own.
#[derive(Default)]
#[repr(align(128))]
pub struct Apart<T>(pub T);

/// An array of `u32` that threads extend, each through a [`Chunk`] of its own. A word is written before anyone else
/// learns its place, and not again unless no one else has, or it is a cell, which is used atomically.
pub struct Words {
    base: *mut u32,
    /// A power of two, less one. So many words are mapped, and as many again, or `LONGEST` if that is less.
    mask: AtomicUsize,
    /// to how many it may grow
    most: usize,
    /// low places lie below this
    low: usize,
    /// the first place that no chunk holds, in the low part and above
    next: Apart<[AtomicUsize; 2]>,
    /// the words that were asked for in the low part
    asked: Apart<AtomicUsize>,
    growing: Apart<Mutex<()>>,
}

// SAFETY: chunks are disjoint, a place is handed to others only after its run was written, and cells are atomic.
unsafe impl Sync for Words {}
// SAFETY: it owns its mapping.
unsafe impl Send for Words {}

/// A part of [`Words`] that one thread may write.
#[derive(Default)]
pub struct Chunk {
    first: usize,
    next: usize,
    end: usize,
}

impl Chunk {
    #[inline(always)]
    pub fn room(&self) -> usize {
        self.end - self.next
    }

    pub fn taken(&self) -> usize {
        self.next - self.first
    }

    /// All its places.
    pub fn places(&self) -> Range<usize> {
        self.first..self.end
    }
}

/// The longest run.
pub const LONGEST: usize = 1 << 23;
const CHUNK: usize = 1 << 16;
const FEW: usize = 1 << 19;

/// The bytes that are mapped for so many words.
fn mapped(len: usize) -> usize {
    4 * (len + len.min(LONGEST))
}

impl Words {
    /// At most `most` words, a power of two. Unless address space is free, they begin as a few, at an address with
    /// much room behind it, and more are mapped there on need.
    pub fn new(most: usize) -> Words {
        let fits = |k: u32| Some((most >> k, most >> k, map(0, mapped(most >> k))?));
        let short = is_short() && most > FEW;
        let (len, most, base) = (short
            .then(|| Some((FEW, most, map_few(mapped(FEW))?)))
            .flatten())
        .or_else(|| (2 * u32::from(short)..=(most / FEW.min(most)).ilog2()).find_map(fits))
        .unwrap_or_else(|| limit(Limit::Memory));
        let low = (len / 4).min(1 << 26);
        Words {
            base: base.cast(),
            mask: AtomicUsize::new(len - 1),
            most,
            low,
            next: Apart([AtomicUsize::new(low), AtomicUsize::new(8)]),
            asked: Apart::default(),
            growing: Apart::default(),
        }
    }

    /// Whether the places below `end` are there.
    fn reach(&self, end: usize) -> bool {
        let _alone = self.growing.0.lock();
        let (len, wider) = (self.mask.load(Relaxed) + 1, end.next_power_of_two());
        if len < wider {
            let from = self.base.addr() + mapped(len);
            if wider > self.most || map(from, mapped(wider) - mapped(len)).is_none() {
                return false;
            }
            self.mask.store(wider - 1, Release);
        }
        true
    }

    /// Room for `need` words or more; `low`: beside the other lists, while there is room.
    pub fn chunk(&self, low: bool, need: usize) -> Option<Chunk> {
        let size = need.max(if low { 1 << 10 } else { CHUNK });
        let low = low && self.asked.0.fetch_add(size, Relaxed) + size < self.low / 2;
        // (a request that is refused moves `next` too, which must not wrap at 32 bits)
        if self.next.0[usize::from(low)].load(Relaxed) > self.most {
            return None;
        }
        let next = self.next.0[usize::from(low)].fetch_add(size, Relaxed);
        let end = next + size;
        let there = if low {
            end <= self.low
        } else {
            self.reach(end)
        };
        there.then_some(Chunk {
            first: next,
            next,
            end,
        })
    }

    /// All that was written into the chunk is taken back, and the pages past so many words are given back.
    pub fn take_back(&self, chunk: &mut Chunk, kept: usize) {
        assert!(chunk.end <= self.mask() + 1);
        let at = |place: usize| self.base.addr() + 4 * place;
        if chunk.next > chunk.first + kept {
            give_back(self.base, pages(at(chunk.first + kept), at(chunk.next)));
        }
        chunk.next = chunk.first;
    }

    /// How many words there may be.
    pub fn most(&self) -> usize {
        self.most
    }

    /// Writes two runs past the first `skip` free words, which stay free until `take`. What it gives is to be dropped before the
    /// next `lay` on this chunk, unless `take` has taken those words: term.rs alone calls it, once for the node in hand.
    #[inline(always)]
    pub fn lay(&self, c: &Chunk, skip: usize, front: &[u32], rest: &[u32]) -> &[u32] {
        let (at, len) = (c.next + skip, front.len() + rest.len());
        assert!(skip + len <= c.room() && c.end <= self.mask() + 1);
        // SAFETY: the words lie in this thread's chunk, past all that anybody reads.
        unsafe {
            (front.iter().zip(at..)).for_each(|(&word, k)| self.base.add(k).write(word));
            (rest.iter().zip(at + front.len()..)).for_each(|(&w, k)| self.base.add(k).write(w));
            std::slice::from_raw_parts(self.base.add(at), len)
        }
    }

    /// Writes `head`, takes it with the `laid` words behind it, and gives its place.
    #[inline(always)]
    pub fn take<const N: usize>(&self, c: &mut Chunk, head: [u32; N], laid: usize) -> u32 {
        let at = c.next;
        assert!(N + laid <= c.room() && c.end <= self.mask() + 1);
        c.next = at + N + laid;
        // SAFETY: the words lie in this thread's chunk, and nobody has their place yet.
        unsafe { self.base.add(at).cast::<[u32; N]>().write(head) };
        at as u32
    }

    #[inline(always)]
    fn mask(&self) -> usize {
        self.mask.load(Relaxed)
    }

    /// A word that is read and written through this alone, once it has been taken.
    #[inline(always)]
    pub fn cell(&self, at: usize) -> &AtomicU32 {
        // SAFETY: it is mapped and aligned, and no run that is handed out holds it.
        unsafe { AtomicU32::from_ptr(self.base.add(at & self.mask())) }
    }

    #[inline(always)]
    pub fn three(&self, at: usize) -> [u32; 3] {
        // SAFETY: as in `get`.
        unsafe { self.base.add(at & self.mask()).cast::<[u32; 3]>().read() }
    }

    /// The `len` words from place `at` on.
    #[inline(always)]
    pub fn get(&self, at: usize, len: usize) -> &[u32] {
        let mask = self.mask();
        // SAFETY: every such range is mapped, and is not written while a node in it is in use.
        unsafe { std::slice::from_raw_parts(self.base.add(at & mask), (len % LONGEST) & mask) }
    }

    #[inline(always)]
    pub fn word(&self, at: usize) -> u32 {
        // SAFETY: as in `get`.
        unsafe { self.base.add(at & self.mask()).read() }
    }
}

impl Drop for Words {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's own, and no borrow of it is left.
        unsafe { libc::munmap(self.base.cast(), mapped(self.mask() + 1)) };
    }
}

/// An address with much room behind it, at which so many bytes are mapped, if address space is not free.
fn map_few(bytes: usize) -> Option<*mut u8> {
    let first = (stack_address() >> 20) * 61;
    let few = |k: usize| map(roomy(first + k)?, bytes);
    is_short().then(|| (0..2048).find_map(few))?
}

/// Words for one thread at a time, zero at first; a power of two of them, and how many they may come to.
pub struct Cells(*mut Cell<u64>, Cell<usize>, usize);

// SAFETY: it owns its mapping, and a `Room` cannot leave the thread that borrows it.
unsafe impl Send for Cells {}

/// A borrow of them, in which a place is cut to their number.
#[derive(Clone, Copy)]
pub struct Room<'h>(&'h [Cell<u64>]);

impl Cells {
    /// All at once where address space is free; else a few, and more on need.
    pub fn new(few: usize, most: usize) -> Option<Cells> {
        assert!(few.is_power_of_two() && most.is_power_of_two() && most as u64 <= 1 << 32);
        let some = map_few(8 * few).map(|base| Cells(base.cast(), few.into(), most));
        let all = |len| reserve(len).map(|base| Cells(base, len.into(), len));
        some.or_else(|| all(most)).or_else(|| all(few))
    }

    pub fn room(&self) -> Room<'_> {
        // SAFETY: the mapping lives as long as `self`, and all zeros is a value.
        Room(unsafe { std::slice::from_raw_parts(self.0, self.1.get()) })
    }

    /// Room for so many, if it is to be had.
    pub fn wider(&self, need: usize) -> Option<Room<'_>> {
        let (len, wider) = (self.1.get(), need.next_power_of_two());
        if len < wider {
            (wider <= self.2).then(|| map(self.0.addr() + 8 * len, 8 * (wider - len)))??;
            self.1.set(wider);
        }
        Some(self.room())
    }
}

impl<'h> Room<'h> {
    #[inline(always)]
    pub fn at(self, place: usize) -> &'h Cell<u64> {
        // SAFETY: the length is a power of two, so the place is cut to less than it.
        unsafe { self.0.get_unchecked(place & self.0.len().wrapping_sub(1)) }
    }

    #[inline(always)]
    pub fn all(self) -> &'h [Cell<u64>] {
        self.0
    }
}

/// The whole pages between two addresses.
fn pages(from: usize, to: usize) -> Range<usize> {
    // SAFETY: it reads a number.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    from.next_multiple_of(page).min(to)..(to / page * page).max(from.next_multiple_of(page).min(to))
}

/// Whether these pages of the memory to which `among` points were given back. On Linux they then read as zero; elsewhere only if they
/// were zero before.
fn give_back<T>(among: *const T, pages: Range<usize>) -> bool {
    let (from, how) = (
        among.with_addr(pages.start).cast_mut().cast(),
        os::ZEROED.unwrap_or(libc::MADV_FREE),
    );
    // SAFETY: each caller names memory that it alone holds and may set to zero.
    pages.is_empty() || unsafe { libc::madvise(from, pages.len(), how) } == 0
}

/// Asks for the pages at once, which are about to be written. (An older system refuses, and nothing is lost.)
pub fn commit(words: &[Cell<u64>]) {
    let all = words.as_ptr_range();
    let whole = pages(all.start.addr(), all.end.addr());
    let from = all.start.with_addr(whole.start).cast_mut().cast();
    if let Some(how) = os::AHEAD {
        // SAFETY: it changes no content.
        unsafe { libc::madvise(from, whole.len(), how) };
    }
}

/// Sets the words to zero, and gives their whole pages back.
pub fn release(words: &[Cell<u64>]) {
    if words.is_empty() {
        return;
    }
    let all = words.as_ptr_range();
    let whole = pages(all.start.addr(), all.end.addr());
    let [from, to] = [whole.start, whole.end].map(|at| (at - all.start.addr()) / 8);
    if os::ZEROED.is_none() {
        words[from..to].iter().for_each(|w| w.set(0));
    }
    let gone = if give_back(all.start, whole) {
        to
    } else {
        from
    };
    words[..from]
        .iter()
        .chain(&words[gone..])
        .for_each(|w| w.set(0));
}

impl Drop for Cells {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's own, and no borrow of it is left.
        unsafe { libc::munmap(self.0.cast(), self.1.get() * 8) };
    }
}

/// A zeroed table whose pages are committed as they are touched.
pub struct Table<T>(*mut T, usize);

// SAFETY: it holds atomics.
unsafe impl<T: Atomic> Sync for Table<T> {}
// SAFETY: it owns its mapping.
unsafe impl<T: Atomic> Send for Table<T> {}

/// # Safety
/// All zeros is a value of the type, which threads may share.
pub unsafe trait Atomic {}
// SAFETY: it is so.
unsafe impl Atomic for AtomicU64 {}

pub fn zeroed<T: Atomic>(len: usize) -> Option<Table<T>> {
    reserve(len).map(|base| Table(base, len))
}

impl<T: Atomic> std::ops::Deref for Table<T> {
    type Target = [T];
    #[inline(always)]
    fn deref(&self) -> &[T] {
        // SAFETY: the mapping lives as long as `self`, and all zeros is such a value.
        unsafe { std::slice::from_raw_parts(self.0, self.1) }
    }
}

impl<T> Drop for Table<T> {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's own, and no borrow of it is left.
        unsafe { libc::munmap(self.0.cast(), self.1 * size_of::<T>()) };
    }
}

/// Words read as a type that is one word.
///
/// # Safety
/// The type is `repr(transparent)` over `u32`.
pub unsafe trait Word: Copy {}
// SAFETY: `ids!` makes it so.
unsafe impl Word for crate::term::Tm {}
// SAFETY: the same.
unsafe impl Word for crate::term::Name {}
// SAFETY: the same.
unsafe impl Word for crate::term::Level {}

#[inline(always)]
pub fn words_as<T: Word>(w: &[u32]) -> &[T] {
    // SAFETY: the layouts are the same.
    unsafe { std::slice::from_raw_parts(w.as_ptr().cast(), w.len()) }
}

#[inline(always)]
pub fn as_words<T: Word>(w: &[T]) -> &[u32] {
    // SAFETY: the layouts are the same.
    unsafe { std::slice::from_raw_parts(w.as_ptr().cast(), w.len()) }
}

/// A machine, kept together with what it borrows, which is dropped after it.
pub struct Tied(
    Box<Machine<'static>>,
    // (the machine keeps a borrow of it, which the move of a `Box` would end)
    #[expect(dead_code)] Rc<Memory>,
    #[expect(dead_code)] Arc<Globals>,
);

// SAFETY: the machine and the memory, which it alone borrows, move together; the tables are `Sync`. No clone of an `Rc` that
// they hold outlives a call of `with` outside them: those that are handed out stay in this crate, on the stack.
unsafe impl Send for Tied {}

impl Tied {
    /// None: the address space is not to be had.
    pub fn new(g: Arc<Globals>, less: u32) -> Option<Tied> {
        let memory = Rc::new(Memory::new(less)?);
        // SAFETY: neither moves, both outlive the machine, and no borrow of them leaves `with`.
        let machine = unsafe { Machine::new(&*Arc::as_ptr(&g), &*Rc::as_ptr(&memory)) };
        Some(Tied(Box::new(machine), memory, g))
    }

    pub fn with<R>(&mut self, f: impl for<'a> FnOnce(&mut Machine<'a>) -> R) -> R {
        f(&mut self.0)
    }
}

/// A borrow that is handed to a value which lives longer, for the time of one call.
#[derive(Default)]
pub struct Lent(Option<*const (dyn crate::need::Source + 'static)>);

impl Lent {
    /// `slot` finds the place in `on`, which holds the borrow while `work` runs and no longer.
    pub fn lend<On, T>(
        on: &mut On,
        slot: fn(&mut On) -> &mut Lent,
        it: &dyn crate::need::Source,
        work: impl FnOnce(&mut On) -> T,
    ) -> T {
        struct Back<'a, On>(&'a mut On, fn(&mut On) -> &mut Lent);
        impl<On> Drop for Back<'_, On> {
            fn drop(&mut self) {
                self.1(self.0).0 = None;
            }
        }
        // SAFETY: only the lifetime changes, and `Back` takes the pointer away before the borrow ends.
        slot(on).0 = Some(unsafe {
            std::mem::transmute::<
                *const (dyn crate::need::Source + '_),
                *const (dyn crate::need::Source + 'static),
            >(it)
        });
        let back = Back(on, slot);
        work(back.0)
    }

    /// What `with` makes of the borrow and of what holds it. Nothing that the borrow lends gets out.
    pub fn with<On, T: 'static>(
        on: &mut On,
        slot: fn(&mut On) -> &mut Lent,
        with: impl FnOnce(&mut On, &dyn crate::need::Source) -> T,
    ) -> T {
        let it = slot(on).0.expect("a task has a source");
        // SAFETY: the pointer is there only while `lend` holds the borrow, and that call is below this one.
        with(on, unsafe { &*it })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn a_chunk_is_written_within_its_room_alone() {
        let words = Words::new(1 << 20);
        let [mut c, other] = [0; 2].map(|_| words.chunk(false, 8).expect("room"));
        assert!(c.places().end <= other.places().start);
        let room = c.room();
        assert_eq!(words.lay(&c, 1, &[5], &[6, 7]), [5, 6, 7]);
        let at = words.take(&mut c, [4], 3) as usize;
        assert_eq!(words.get(at, 4), [4, 5, 6, 7]);
        let past = |work: &mut dyn FnMut()| catch_unwind(AssertUnwindSafe(work)).is_err();
        assert!(past(&mut || _ = words.lay(&c, room - 4, &[1], &[])));
        assert!(past(&mut || _ = words.take(&mut c, [1], room - 4)));
        words.take_back(&mut c, 0);
        assert_eq!(c.room(), room);
    }

    #[test]
    fn no_chunk_lies_past_the_last_word_and_any_place_may_be_read() {
        let words = Words::new(1 << 20);
        assert!(words.chunk(false, (1 << 20) + 1).is_none());
        for at in [(1 << 20) - 1, 1 << 20, u32::MAX as usize, usize::MAX] {
            assert_eq!((words.word(at), words.three(at)), (0, [0; 3]));
            assert!(words.get(at, usize::MAX).iter().all(|&w| w == 0));
        }
    }

    #[test]
    fn cells_cut_a_place_to_their_number_and_are_released_to_zero() {
        let cells = Cells::new(1 << 12, 1 << 14).expect("room");
        assert!(cells.wider((1 << 14) + 1).is_none());
        let room = cells.wider(1 << 14).expect("room");
        room.at(usize::MAX).set(3);
        assert_eq!(room.at((1 << 14) - 1).get(), 3);
        room.all().iter().for_each(|w| w.set(1));
        release(&room.all()[3..5000]);
        let zero = |k: usize| room.at(k).get() == 0;
        assert!((0..1 << 14).all(|k| zero(k) == (3..5000).contains(&k)));
    }
}
