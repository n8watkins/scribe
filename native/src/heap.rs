//! The bytes the shell's own allocations hold right now, for the memory
//! proofs: Windows reports the private working set and the commit, which
//! also count what the heap keeps after a free. Beside them, this count
//! says whether memory left after closing a page or the window is still
//! held (live) or only kept by the allocator.
//!
//! [`Counting`] wraps the system allocator; the binary installs it
//! (`main.rs`). Each call adds or takes its size from one relaxed atomic.
//! A proof run (`--frame-proof`) also turns on [`track_detail`], which
//! [`detail`] reads: where the bytes are.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

static LIVE: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, counting what it holds.
pub struct Counting;

// SAFETY: every call goes straight to the system allocator with the
// caller's arguments; the counters only add and take the sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, unchanged.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            if DETAIL.load(Ordering::Relaxed) {
                detail_in(p as usize, layout.size(), 0);
            }
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, unchanged.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            if DETAIL.load(Ordering::Relaxed) {
                detail_in(p as usize, layout.size(), 0);
            }
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if DETAIL.load(Ordering::Relaxed) {
            detail_out(ptr as usize, layout.size());
        }
        // SAFETY: a pointer this allocator gave out, with its layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // The old block leaves the table before the system can hand its
        // address to another thread's allocation, and comes back if the
        // realloc fails (the block is then unchanged).
        let detail = DETAIL.load(Ordering::Relaxed);
        let old = if detail {
            big_out(ptr as usize, layout.size())
        } else {
            None
        };
        // SAFETY: as the caller asked, with the same pointer and layout.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if p.is_null() {
            if let Some(old) = old {
                big_put(old);
            }
        } else {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            LIVE.fetch_add(new_size, Ordering::Relaxed);
            if detail {
                count_out(layout.size());
                detail_in(p as usize, new_size, layout.size());
            }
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

/// Asks Windows to take back what its heaps keep of freed memory. The
/// segment heap (the exe's manifest) does it by itself only bit by bit, so
/// a closed window's memory stayed with Scribe in the tray. A refusal
/// changes nothing.
pub fn give_back() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
        use windows_sys::Win32::System::SystemServices::{
            HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
        };
        let ask = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
            Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
            Flags: 0,
        };
        // SAFETY: no heap named means all of the process's; the structure
        // and its size are the documented ones and are only read.
        let done = unsafe {
            HeapSetInformation(
                core::ptr::null_mut(),
                HeapOptimizeResources,
                (&raw const ask).cast(),
                size_of::<HEAP_OPTIMIZE_RESOURCES_INFORMATION>(),
            )
        };
        if done == 0 {
            log::debug!("Windows did not take the heaps' free memory back");
        }
    }
}

// ---- where the live count is: by size, and the large blocks ----
//
// For the memory proofs' reports (`heap detail`, `scripts/round_trips.ps1`):
// a step in the live count shows here as one block that grew, with its
// size, what it grew from, its thread and when. The round-trip proof's
// 0.2 MB step was found this way (a 212,992-byte block that doubled from
// 106,496: Slint's glyph cache, `glyph_warm.rs`).
//
// Off unless a proof run turns it on (`track_detail`, at startup with
// `--frame-proof`): the shipped app pays one relaxed load and a branch an
// allocation. On, every allocation adds to its power-of-two size class
// (one cache line each), and blocks of 16 KiB or more, which are rare,
// take a short lock on a table of 512.

static DETAIL: AtomicBool = AtomicBool::new(false);

/// Turns on the size classes and the table of large blocks, for a proof
/// run. They count from here on: a block made before and freed after is
/// taken from its class only down to zero.
pub fn track_detail() {
    DETAIL.store(true, Ordering::Relaxed);
}

/// Size classes: class `b` holds sizes from 2^(b-1) up to 2^b - 1.
const BUCKETS: usize = 40;

#[repr(align(64))]
struct Bucket {
    bytes: AtomicUsize,
    count: AtomicUsize,
}

static CLASSES: [Bucket; BUCKETS] = [const {
    Bucket {
        bytes: AtomicUsize::new(0),
        count: AtomicUsize::new(0),
    }
}; BUCKETS];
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

const EMPTY: Big = Big {
    ptr: 0,
    size: 0,
    from: 0,
    thread: 0,
    ms: 0,
    seq: 0,
};

struct Table(core::cell::UnsafeCell<[Big; SLOTS]>);
// SAFETY: every access holds LOCK.
unsafe impl Sync for Table {}
static TABLE: Table = Table(core::cell::UnsafeCell::new([EMPTY; SLOTS]));
static LOCK: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);
/// Large blocks not listed because the table was full.
static DROPPED: AtomicUsize = AtomicUsize::new(0);

fn bucket(size: usize) -> usize {
    (usize::BITS - size.leading_zeros()).min(BUCKETS as u32 - 1) as usize
}

fn detail_in(ptr: usize, size: usize, from: usize) {
    let class = &CLASSES[bucket(size)];
    class.bytes.fetch_add(size, Ordering::Relaxed);
    class.count.fetch_add(1, Ordering::Relaxed);
    if size >= LARGE {
        let (ms, thread) = now_ms_and_thread();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        big_put(Big {
            ptr,
            size,
            from,
            thread,
            ms,
            seq,
        });
    }
}

fn detail_out(ptr: usize, size: usize) {
    count_out(size);
    let _ = big_out(ptr, size);
}

/// Takes a block from its size class, down to zero (it may have been made
/// before the count was turned on).
fn count_out(size: usize) {
    let class = &CLASSES[bucket(size)];
    take_down_to_zero(&class.bytes, size);
    take_down_to_zero(&class.count, 1);
}

fn take_down_to_zero(counter: &AtomicUsize, n: usize) {
    let mut now = counter.load(Ordering::Relaxed);
    while let Err(seen) = counter.compare_exchange_weak(
        now,
        now.saturating_sub(n),
        Ordering::Relaxed,
        Ordering::Relaxed,
    ) {
        now = seen;
    }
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

/// Runs `f` on the table under LOCK. `f` must not allocate: an allocation
/// of 16 KiB or more would come back here and wait for the lock forever.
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

fn big_put(big: Big) {
    let listed = with_table(|t| match t.iter_mut().find(|b| b.ptr == 0) {
        Some(slot) => {
            *slot = big;
            true
        }
        None => false,
    });
    if !listed {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

fn big_out(ptr: usize, size: usize) -> Option<Big> {
    if size < LARGE {
        return None;
    }
    with_table(|t| {
        t.iter_mut().find(|b| b.ptr == ptr).map(|slot| {
            let big = *slot;
            slot.ptr = 0;
            big
        })
    })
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
/// it was made. One `;`-separated line; says so when [`track_detail`] is
/// off.
pub fn detail() -> String {
    let (now, me) = now_ms_and_thread();
    let mut out = format!("live {} at {now} ms, UI thread {me}", live_bytes());
    if !DETAIL.load(Ordering::Relaxed) {
        out.push_str("; detail is off (a proof run turns it on)");
        return out;
    }
    for (b, class) in CLASSES.iter().enumerate() {
        let c = class.count.load(Ordering::Relaxed);
        if c > 0 {
            let lo = if b == 0 { 0 } else { 1usize << (b - 1) };
            out.push_str(&format!(
                "; b{lo}+ {c}x {}",
                class.bytes.load(Ordering::Relaxed)
            ));
        }
    }
    // A copy of the table taken under the lock without allocating (see
    // `with_table`), read after it is let go.
    let copy: [Big; SLOTS] = with_table(|t| *t);
    let mut bigs: Vec<Big> = copy.iter().filter(|b| b.ptr != 0).copied().collect();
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
    let dropped = DROPPED.load(Ordering::Relaxed);
    if dropped > 0 {
        out.push_str(&format!(
            "; {dropped} large blocks not listed (the table of {SLOTS} was full)"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_held_outlives_giving_the_rest_back() {
        let kept: Vec<Vec<u8>> = (0..200).map(|n| vec![n; 5000]).collect();
        drop(vec![1_u8; 1 << 20]);
        give_back();
        assert!((0..200).zip(&kept).all(|(n, v)| *v == vec![n; 5000]));
    }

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
