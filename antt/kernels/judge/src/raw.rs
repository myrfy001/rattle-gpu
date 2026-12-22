// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! The file with the `unsafe` code, four calls of which term.rs answers for: memory that is reserved whole and committed as it is touched.

use crate::globals::Globals;
use crate::limit::{Limit, Meter, limit, stack_address};
use crate::machine::{Machine, Memory};
use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::atomic::Ordering::{Relaxed, Release};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex};

#[cfg(test)]
mod tests;

/// Miri has not these three: what the system may do is done here.
#[cfg(miri)]
mod libc {
    pub use ::libc::*;

    pub const MAP_NORESERVE: c_int = 0;

    pub unsafe fn getrlimit(_: __rlimit_resource_t, limit: *mut rlimit) -> c_int {
        // SAFETY: the caller's.
        unsafe { (*limit).rlim_cur = RLIM_INFINITY };
        0
    }

    /// Of pages that are free to be taken, every other one is.
    pub unsafe fn madvise(at: *mut c_void, len: usize, how: c_int) -> c_int {
        let (page, step) = (super::page(), if how == MADV_FREE { 2 } else { 1 });
        for k in (0..len / page)
            .step_by(step)
            .filter(|_| how != MADV_POPULATE_WRITE)
        {
            // SAFETY: the caller's.
            unsafe { at.byte_add(k * page).write_bytes(0, page) };
        }
        0
    }
}

/// Windows has not these: what the system may do is done here. Linux gives a mapping made with `MAP_NORESERVE` its pages
/// as they are first touched, and charges nothing for the rest; the tables of this file reserve tens of GiB of which a
/// check touches little. So `mmap` only reserves, with no access, and notes the range in `lazy`: a vectored handler there
/// commits the 64 KiB around the first access to it. A mapping is asked for at one address only where it grows a mapping of
/// this file's own, so a reservation of `lazy`'s that lies there is taken for ours.
#[cfg(windows)]
mod libc {
    pub use ::libc::{c_int, c_void};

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

    // SAFETY: the three calls take a handle, bytes and sizes, write to the error output and `written` alone, and the last
    // ends the process that calls it.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn WriteFile(file: *mut c_void, bytes: *const u8, len: usize, written: *mut u32, overlapped: *mut c_void) -> i32;
        fn TerminateProcess(process: *mut c_void, status: u32) -> i32;
    }

    /// The reservations whose pages are committed as they are first touched.
    mod lazy {
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Mutex;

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
        if asked != 0 && lazy::holds(asked, till) {
            return at;
        }
        // SAFETY: where nothing lies, a fresh reservation replaces none, and the system chooses the address if `at` is 0.
        // Where the caller names an address, the system refuses it if anything is reserved there, as MAP_FIXED_NOREPLACE
        // does, and gives it as asked: the mappings of this file begin on a multiple of 64 KiB or lie one of `lazy`'s.
        let base = unsafe { VirtualAlloc(at, len, RESERVE, NOACCESS) };
        if base.is_null() {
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

/// The bytes that the process may map, or those that it may write if they are fewer.
pub fn address_space() -> usize {
    let [all, written] = [libc::RLIMIT_AS, libc::RLIMIT_DATA].map(|resource| {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: it writes to `limit` alone.
        unsafe { libc::getrlimit(resource, &mut limit) };
        limit.rlim_cur as usize
    });
    all.min(written)
}

/// Whether the process may map less than 64 TiB.
pub fn is_short() -> bool {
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

fn page() -> usize {
    // SAFETY: it reads a number.
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize }
}

/// What threads write, on cache lines of its own.
#[derive(Default)]
#[repr(align(128))]
pub struct Apart<T>(pub T);

/// An array of `u32` that threads extend, each through a [`Chunk`] of its own. A word is written before anyone else
/// learns its place, and not again unless no one else has; but for [`Words::cell`]s, which are atomic from then on.
pub struct Words {
    base: *mut u32,
    /// A power of two, less one. So many words are mapped, as many again, or `LONGEST` if that is less, and 2¹⁴ more.
    mask: AtomicUsize,
    /// to how many it may grow
    most: usize,
    /// low places lie below this
    low: usize,
    /// the first place that no chunk holds, in the low part and above
    next: Apart<[AtomicUsize; 2]>,
    /// the words that were asked for in the low part
    asked: AtomicUsize,
    growing: Mutex<()>,
}

// SAFETY: chunks are disjoint, a place is handed to others only after its run was written, and cells are atomic.
unsafe impl Sync for Words {}
// SAFETY: it owns its mapping.
unsafe impl Send for Words {}

/// A part of [`Words`] that one thread may write.
#[derive(Default)]
pub struct Chunk {
    /// what was written from here on may be taken back
    mark: usize,
    next: usize,
    end: usize,
}

impl Chunk {
    pub fn room(&self) -> usize {
        self.end - self.next
    }

    pub fn mark(&mut self) {
        self.mark = self.next;
    }

    pub fn take_back(&mut self) {
        self.next = self.mark;
    }

    pub fn since_mark(&self, at: usize) -> bool {
        (self.mark..self.next).contains(&at)
    }
}

/// The longest run.
pub const LONGEST: usize = 1 << 23;
const CHUNK: usize = 1 << 16;
const FEW: usize = 1 << 19;

/// The bytes that are mapped for so many words.
fn mapped(len: usize) -> usize {
    4 * (len + len.min(LONGEST) + (1 << 14))
}

/// A place in [`Words`]. Its readers take `k` modulo 16, so they go at most 15 words past what `get` reaches.
#[derive(Clone, Copy)]
pub struct Near<'a>(*const u32, usize, PhantomData<&'a Words>);

impl<'a> Near<'a> {
    #[inline(always)]
    pub fn word(self, k: usize) -> u32 {
        // SAFETY: `mapped` maps 2¹⁴ words past all that `get` reaches, and the writers' callers see to it that it is not being written.
        unsafe { self.0.add(k % 16).read() }
    }

    #[inline(always)]
    pub fn fetch(self) {
        fetch(self.0);
    }

    /// The `len` words from the k-th on.
    #[inline(always)]
    pub fn run(self, k: usize, len: usize) -> &'a [u32] {
        // SAFETY: the same.
        unsafe { std::slice::from_raw_parts(self.0.add(k % 16), (len % LONGEST) & self.1) }
    }
}

impl Words {
    /// At most `most` words, a power of two. Unless address space is free, they begin as a few, at an address with
    /// much room behind it, and more are mapped there on need.
    pub fn new(most: usize) -> Words {
        Words::begin(most, is_short() && most > FEW)
    }

    fn begin(most: usize, short: bool) -> Words {
        let first = (stack_address() >> 20) * 61;
        let few = |k: usize| Some((FEW, most, map(roomy(first + k)?, mapped(FEW))?));
        let fits = |k: u32| Some((most >> k, most >> k, map(0, mapped(most >> k))?));
        let (len, most, base) = (short.then(|| (0..2048).find_map(few)).flatten())
            .or_else(|| (2 * u32::from(short)..most.ilog2()).find_map(fits))
            .unwrap_or_else(|| limit(Limit::Memory));
        let low = (len / 4).min(1 << 23);
        Words {
            base: base.cast(),
            mask: AtomicUsize::new(len - 1),
            most,
            low,
            next: Apart([AtomicUsize::new(low), AtomicUsize::new(8)]),
            asked: AtomicUsize::new(0),
            growing: Mutex::default(),
        }
    }

    /// Whether the places below `end` are there.
    fn reach(&self, end: usize) -> bool {
        let _alone = self.growing.lock();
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

    /// No place has been given from here on.
    #[cfg(test)]
    pub fn top(&self) -> usize {
        self.next.0[0].load(Relaxed)
    }

    /// All places are given that 31 bits can name.
    pub fn ended(&self) -> bool {
        self.next.0[0].load(Relaxed) >= 1 << 31
    }

    pub fn low_taken(&self) -> usize {
        self.asked.load(Relaxed)
    }

    /// Room for `need` words or more; `low`: beside the other lists, while there is room.
    pub fn chunk(&self, low: bool, need: usize) -> Option<Chunk> {
        let size = need.max(if low { 1 << 10 } else { CHUNK });
        let low = low && self.asked.fetch_add(size, Relaxed) + size < self.low / 2;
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
            mark: next,
            next,
            end,
        })
    }

    /// Gives back the pages of a chunk's free part.
    ///
    /// # Safety
    /// No one reads that part, or holds a borrow of it.
    pub unsafe fn recycle(&self, chunk: &mut Chunk) {
        let at = |place: usize| self.base.addr() + 4 * place;
        give_back(self.base, pages(at(chunk.next), at(chunk.end)));
    }

    /// Writes `head` and `tail`, and gives the place of `head`.
    ///
    /// # Safety
    /// No one reads the chunk's free part, or holds a borrow of it.
    #[inline]
    pub unsafe fn push<const N: usize>(&self, c: &mut Chunk, head: &[u32; N], tail: &[u32]) -> u32 {
        let at = c.next;
        assert!(N + tail.len() <= c.room() && c.end <= self.mask() + 1);
        c.next = at + N + tail.len();
        // SAFETY: at..c.next lies in that part, which is mapped.
        unsafe {
            self.base.add(at).cast::<[u32; N]>().write(*head);
            (tail.iter().zip(at + N..)).for_each(|(&word, k)| self.base.add(k).write(word));
        }
        at as u32
    }

    /// Writes a word again.
    ///
    /// # Safety
    /// No one reads it meanwhile, or holds a borrow of it.
    pub unsafe fn mend(&self, c: &mut Chunk, at: usize, word: u32) {
        assert!(c.since_mark(at));
        // SAFETY: it is mapped, and the rest is the caller's.
        unsafe { self.base.add(at & self.mask()).write(word) }
    }

    /// # Safety
    /// While the borrow lasts, and once others know its place, the word is used in this way alone.
    #[inline(always)]
    pub unsafe fn cell(&self, at: usize) -> &AtomicU32 {
        // SAFETY: it is mapped and aligned, and the rest is the caller's.
        unsafe { AtomicU32::from_ptr(self.base.add(at & self.mask())) }
    }

    #[inline(always)]
    fn mask(&self) -> usize {
        self.mask.load(Relaxed)
    }

    /// The `len` words from place `at` on.
    #[inline(always)]
    pub fn get(&self, at: usize, len: usize) -> &[u32] {
        let mask = self.mask();
        // SAFETY: every such range is mapped, and the writers' callers see to it that it is not written meanwhile.
        unsafe { std::slice::from_raw_parts(self.base.add(at & mask), (len % LONGEST) & mask) }
    }

    #[inline(always)]
    pub fn near(&self, at: usize) -> Near<'_> {
        let mask = self.mask();
        Near(self.base.wrapping_add(at & mask), mask, PhantomData)
    }

    #[inline(always)]
    pub fn word(&self, at: usize) -> u32 {
        // SAFETY: as above.
        unsafe { self.base.add(at & self.mask()).read() }
    }
}

/// For the tests, in which Miri judges each call.
#[cfg(test)]
impl Words {
    fn pushed<const N: usize>(&self, c: &mut Chunk, head: &[u32; N], tail: &[u32]) -> u32 {
        // SAFETY: the test's.
        unsafe { self.push(c, head, tail) }
    }

    fn mended(&self, c: &mut Chunk, at: usize, word: u32) {
        // SAFETY: the same.
        unsafe { self.mend(c, at, word) }
    }

    fn recycled(&self, c: &mut Chunk) {
        // SAFETY: the same.
        unsafe { self.recycle(c) }
    }

    fn link(&self, at: usize) -> &AtomicU32 {
        // SAFETY: the same.
        unsafe { self.cell(at) }
    }
}

impl Drop for Words {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's own, and no borrow of it is left.
        unsafe { libc::munmap(self.base.cast(), mapped(self.mask() + 1)) };
    }
}

/// So many words of a room, and of what is mapped past its end, that no `u16` lies outside.
pub type Window = [Cell<u64>; 1 << 16];

/// Words for one thread at a time, zero at first; a power of two of them.
pub struct Cells(*mut Cell<u64>, usize);

// SAFETY: it owns its mapping, and a `Room` cannot leave the thread that borrows it.
unsafe impl Send for Cells {}

/// A borrow of them, in which a place is cut to their number.
#[derive(Clone, Copy)]
pub struct Room<'h> {
    base: *const Cell<u64>,
    /// their number, less one
    mask: usize,
    of: PhantomData<&'h Cell<u64>>,
}

impl Cells {
    /// None: the address space is not to be had.
    pub fn new(len: usize) -> Option<Cells> {
        assert!(len.is_power_of_two());
        reserve(len + size_of::<Window>() / 8).map(|base| Cells(base, len))
    }

    pub fn room(&self) -> Room<'_> {
        Room {
            base: self.0,
            mask: self.1 - 1,
            of: PhantomData,
        }
    }
}

impl<'h> Room<'h> {
    #[inline(always)]
    pub fn at(self, place: usize) -> &'h Cell<u64> {
        &self.window(place)[0]
    }

    #[inline(always)]
    pub fn all(self) -> &'h [Cell<u64>] {
        // SAFETY: the mapping lives as long as the borrow, and all zeros is a value.
        unsafe { std::slice::from_raw_parts(self.base, self.mask + 1) }
    }

    #[inline(always)]
    fn window(self, place: usize) -> &'h Window {
        // SAFETY: the same; the place is cut to the room, and a window more is mapped.
        unsafe { &*self.base.add(place & self.mask).cast() }
    }

    /// From a place that needs no cutting, unless the caller is wrong.
    #[inline(always)]
    pub fn from(self, place: usize) -> &'h Window {
        assert!(place <= self.mask);
        self.window(place)
    }

    /// Where the window begins.
    #[inline(always)]
    pub fn place(self, it: &Window) -> usize {
        it.as_ptr().addr().wrapping_sub(self.base.addr()) / 8
    }
}

/// The whole pages between two addresses.
fn pages(from: usize, to: usize) -> Range<usize> {
    let page = page();
    from.next_multiple_of(page).min(to)..(to / page * page).max(from.next_multiple_of(page).min(to))
}

/// Whether they were given back, of the memory to which `among` points. On Linux they then read as zero; elsewhere
/// only if they were zero before.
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
        unsafe { libc::munmap(self.0.cast(), self.1 * 8 + size_of::<Window>()) };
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

#[inline(always)]
pub fn prefetch<T>(it: &T) {
    fetch(std::ptr::from_ref(it));
}

#[inline(always)]
fn fetch<T>(_at: *const T) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: a hint, which reads nothing.
    unsafe {
        use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        _mm_prefetch::<_MM_HINT_T0>(_at.cast())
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
    #[expect(dead_code)] Box<Memory>,
    Arc<Globals>,
    /// the words of its heap
    usize,
);

// SAFETY: the machine and the memory, which it alone borrows, move together; the tables are `Sync`.
unsafe impl Send for Tied {}

impl Tied {
    /// With a heap of so many words. None: the address space is not to be had, or the session's machines would take
    /// more than half of it. For a heap past 2³² words it counts as 128 TiB at most, which is what systems give.
    pub fn new(g: Arc<Globals>, words: usize) -> Option<Tied> {
        let bits = if words as u64 > 1 << 32 { 47 } else { 63 };
        let space = (address_space() as u64).min(1 << bits);
        let fits = |all: usize| words <= 1 << 20 || (all + words) as u64 <= space / 2 / 14;
        (g.rooms
            .try_update(Relaxed, Relaxed, |all| fits(all).then_some(all + words)))
        .ok()?;
        let Some(memory) = Memory::new(words).map(Box::new) else {
            g.rooms.fetch_sub(words, Relaxed);
            return None;
        };
        // SAFETY: neither moves, both outlive the machine, and no borrow of them leaves `with`.
        let machine = unsafe { Machine::new(&*Arc::as_ptr(&g), &*std::ptr::from_ref(&*memory)) };
        Some(Tied(Box::new(machine), memory, g, words))
    }

    /// Another over the same tables, which takes this one's room among the terms.
    pub fn another(&mut self, words: usize) -> Option<Tied> {
        let mut other = Tied::new(self.2.clone(), words)?;
        std::mem::swap(&mut other.0.pen, &mut self.0.pen);
        Some(other)
    }

    pub fn with<R>(&mut self, f: impl for<'a> FnOnce(&mut Machine<'a>) -> R) -> R {
        f(&mut self.0)
    }

    pub fn meter(&mut self) -> &mut Meter {
        &mut self.0.meter
    }
}

impl Drop for Tied {
    fn drop(&mut self) {
        self.2.rooms.fetch_sub(self.3, Relaxed);
    }
}
