//! The bytes the shell's own allocations hold right now, for the memory
//! proofs: Windows reports the private working set and the commit, which
//! also count what the heap keeps after a free. Beside them, this count
//! says whether memory left after closing a page or the window is still
//! held (live) or only kept by the allocator.
//!
//! [`Counting`] wraps the system allocator; the binary installs it
//! (`main.rs`). Each call adds or takes its size from relaxed atomics (the
//! total and its size class); [`detail`] says where the bytes are.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static LIVE: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, counting what it holds.
pub struct Counting;

// SAFETY: every call goes straight to the system allocator with the
// caller's arguments; the counter only adds and takes the sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, unchanged.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            count_in(layout.size());
            big_in(p as usize, layout.size(), 0);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, unchanged.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            count_in(layout.size());
            big_in(p as usize, layout.size(), 0);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        big_out(ptr as usize, layout.size());
        // SAFETY: a pointer this allocator gave out, with its layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        count_out(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as the caller asked, with the same pointer and layout.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            big_out(ptr as usize, layout.size());
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            LIVE.fetch_add(new_size, Ordering::Relaxed);
            count_out(layout.size());
            count_in(new_size);
            big_in(p as usize, new_size, layout.size());
        }
        p
    }
}

/// The bytes the shell's Rust allocations hold now (0 when [`Counting`] is
/// not the binary's allocator). Memory Windows libraries take from their
/// own heaps is not in it.
pub fn live_bytes() -> usize {
    LIVE.load(Ordering::Relaxed)
}

// ---- where the live count is: by size, and the large blocks ----
//
// For the memory proofs' reports (`heap detail`, `scripts/round_trips.ps1`):
// a step in the live count shows here as one block that grew, with its
// size, what it grew from, its thread and when. The round-trip proof's
// 0.2 MB step was found this way (a 212,992-byte block that doubled from
// 106,496: Slint's glyph cache, `glyph_warm.rs`). The live count of each
// power-of-two size class costs two more relaxed atomics an allocation;
// blocks of 16 KiB or more, which are rare, take a short lock.

/// Size classes: class `b` holds sizes from 2^(b-1) up to 2^b - 1.
const BUCKETS: usize = 40;
static BUCKET_BYTES: [AtomicUsize; BUCKETS] = [const { AtomicUsize::new(0) }; BUCKETS];
static BUCKET_COUNT: [AtomicUsize; BUCKETS] = [const { AtomicUsize::new(0) }; BUCKETS];
const LARGE: usize = 16 * 1024;
const SLOTS: usize = 512;

#[derive(Clone, Copy)]
struct Big {
    ptr: usize,
    size: usize,
    from: usize,
    thread: u32,
    ms: u64,
    seq: u64,
}

struct Table(core::cell::UnsafeCell<[Big; SLOTS]>);
// SAFETY: every access holds LOCK.
unsafe impl Sync for Table {}
static TABLE: Table = Table(core::cell::UnsafeCell::new(
    [Big {
        ptr: 0,
        size: 0,
        from: 0,
        thread: 0,
        ms: 0,
        seq: 0,
    }; SLOTS],
));
static LOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn bucket(size: usize) -> usize {
    (usize::BITS - size.leading_zeros()).min(BUCKETS as u32 - 1) as usize
}

fn count_in(size: usize) {
    let b = bucket(size);
    BUCKET_BYTES[b].fetch_add(size, Ordering::Relaxed);
    BUCKET_COUNT[b].fetch_add(1, Ordering::Relaxed);
}

fn count_out(size: usize) {
    let b = bucket(size);
    BUCKET_BYTES[b].fetch_sub(size, Ordering::Relaxed);
    BUCKET_COUNT[b].fetch_sub(1, Ordering::Relaxed);
}

#[cfg(windows)]
fn now_ms_and_thread() -> (u64, u32) {
    // SAFETY: plain reads of the clock and the thread id.
    unsafe {
        (
            windows_sys::Win32::System::SystemInformation::GetTickCount64(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        )
    }
}
#[cfg(not(windows))]
fn now_ms_and_thread() -> (u64, u32) {
    (0, 0)
}

fn with_table<R>(f: impl FnOnce(&mut [Big; SLOTS]) -> R) -> R {
    while LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        std::hint::spin_loop();
    }
    // SAFETY: LOCK is held.
    let r = f(unsafe { &mut *TABLE.0.get() });
    LOCK.store(false, Ordering::Release);
    r
}

fn big_in(ptr: usize, size: usize, from: usize) {
    if size < LARGE {
        return;
    }
    let (ms, thread) = now_ms_and_thread();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    with_table(|t| {
        if let Some(slot) = t.iter_mut().find(|b| b.ptr == 0) {
            *slot = Big {
                ptr,
                size,
                from,
                thread,
                ms,
                seq,
            };
        }
    });
}

fn big_out(ptr: usize, size: usize) {
    if size < LARGE {
        return;
    }
    with_table(|t| {
        if let Some(slot) = t.iter_mut().find(|b| b.ptr == ptr) {
            slot.ptr = 0;
        }
    });
}

#[cfg(windows)]
fn thread_name(id: u32) -> String {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::System::Threading::{
        GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: a handle opened and closed here; the description is freed
    // with LocalFree as GetThreadDescription asks.
    unsafe {
        let h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id);
        if h.is_null() {
            return "(gone)".into();
        }
        let mut p: windows_sys::core::PWSTR = core::ptr::null_mut();
        let mut name = String::new();
        if GetThreadDescription(h, &mut p) >= 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            name = String::from_utf16_lossy(core::slice::from_raw_parts(p, n));
            LocalFree(p.cast());
        }
        CloseHandle(h);
        name
    }
}
#[cfg(not(windows))]
fn thread_name(_: u32) -> String {
    String::new()
}

/// The live count by size, and every live block of 16 KiB or more: its
/// size, what it grew from (a realloc), its thread, when and in what order
/// it was made. One `;`-separated line.
pub fn detail() -> String {
    let (now, me) = now_ms_and_thread();
    let mut out = format!("live {} at {now} ms, UI thread {me}", live_bytes());
    for b in 0..BUCKETS {
        let c = BUCKET_COUNT[b].load(Ordering::Relaxed);
        if c > 0 {
            let lo = if b == 0 { 0 } else { 1usize << (b - 1) };
            out.push_str(&format!(
                "; b{lo}+ {c}x {}",
                BUCKET_BYTES[b].load(Ordering::Relaxed)
            ));
        }
    }
    let mut bigs: Vec<Big> = with_table(|t| t.iter().filter(|b| b.ptr != 0).copied().collect());
    bigs.sort_by_key(|b| b.seq);
    for b in bigs {
        out.push_str(&format!(
            "; big {} from {} thread {} '{}' at {} ms seq {}",
            b.size,
            b.from,
            b.thread,
            thread_name(b.thread),
            b.ms,
            b.seq
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_follows_what_is_held() {
        let counting = Counting;
        let layout = Layout::from_size_align(4096, 8).unwrap();
        let before = live_bytes();
        // SAFETY: a valid layout; the block is freed with the same layout.
        unsafe {
            let p = counting.alloc(layout);
            assert!(!p.is_null());
            assert!(live_bytes() >= before + 4096);
            let p = counting.realloc(p, layout, 8192);
            assert!(!p.is_null());
            counting.dealloc(p, Layout::from_size_align(8192, 8).unwrap());
        }
    }
}
