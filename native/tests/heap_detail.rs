//! `heap::detail` with the shell's own allocator installed, as in a proof
//! run: with more than 256 large blocks live, listing them once took a
//! large allocation under the table's lock, which came back for the same
//! lock and waited for good. Now the list is read from a copy, and blocks
//! beyond the table's 512 are counted as not listed.

use std::sync::mpsc;
use std::time::Duration;

use scribe_native::heap::{Counting, detail, track_detail};

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const BLOCK: usize = 16 * 1024;

fn count_listed(text: &str) -> usize {
    text.split("; ")
        .filter(|part| part.starts_with(&format!("big {BLOCK} ")))
        .count()
}

#[test]
fn detail_lists_many_large_blocks_and_says_what_it_left_out() {
    track_detail();
    let (done, answer) = mpsc::channel();
    // On its own thread, so a lock that is never let go fails the test
    // instead of hanging it.
    std::thread::spawn(move || {
        let mut held: Vec<Vec<u8>> = (0..300).map(|_| vec![1u8; BLOCK]).collect();
        let at_300 = detail();
        held.extend((0..300).map(|_| vec![2u8; BLOCK]));
        let at_600 = detail();
        drop(held);
        let _ = done.send((at_300, at_600));
    });
    let (at_300, at_600) = answer
        .recv_timeout(Duration::from_secs(120))
        .expect("detail() never answered: the table's lock was not let go");
    assert!(
        count_listed(&at_300) >= 300,
        "{} blocks listed of 300",
        count_listed(&at_300)
    );
    let listed = count_listed(&at_600);
    assert!(
        (300..=512).contains(&listed),
        "{listed} blocks listed of 600"
    );
    assert!(
        at_600.contains("not listed (the table of 512 was full)"),
        "{at_600}"
    );
}
