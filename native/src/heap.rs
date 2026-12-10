//! The bytes the shell's own allocations hold right now, for the memory
//! proofs: Windows reports the private working set and the commit, which
//! also count what the heap keeps after a free. Beside them, this count
//! says whether memory left after closing a page or the window is still
//! held (live) or only kept by the allocator.
//!
//! [`Counting`] wraps the system allocator; the binary installs it
//! (`main.rs`). Each call adds or takes its size from one relaxed atomic.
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
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, unchanged.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: a pointer this allocator gave out, with its layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as the caller asked, with the same pointer and layout.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            LIVE.fetch_add(new_size, Ordering::Relaxed);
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
