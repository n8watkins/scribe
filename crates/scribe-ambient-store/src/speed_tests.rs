//! How long reading and searching take in a big store. Not part of the normal
//! run:
//!
//! ```text
//! cargo test -p scribe-ambient-store --release -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

use chrono::TimeDelta;
use uuid::Uuid;

use crate::*;

/// A day of talk from morning to night: about 14 hours of 10-second phrases.
const A_DAY: i64 = 5_000;
const DAYS: i64 = 100;
const VOCABULARY: usize = 20_000;

/// The nth most common word. The letters keep them apart.
fn word(n: usize) -> String {
    let mut n = n + 26;
    let mut word = String::from("w");
    while n > 0 {
        word.push(char::from(b'a' + (n % 26) as u8));
        n /= 26;
    }
    word
}

/// As in speech, few words are most of it.
fn say(rng: &mut fastrand::Rng, vocabulary: &[String]) -> String {
    let words: Vec<&str> = (0..rng.usize(4..40))
        .map(|_| {
            let rank = (VOCABULARY as f64).powf(rng.f64()) as usize - 1;
            vocabulary[rank].as_str()
        })
        .collect();
    words.join(" ")
}

fn start() -> Moment {
    "2026-09-01T08:00:00-07:00".parse().unwrap()
}

/// The slowest of a few runs, after one that fills the caches.
fn time<T>(what: &str, limit_ms: u64, mut work: impl FnMut() -> T) -> T {
    let mut last = work();
    let mut slowest = Duration::ZERO;
    for _ in 0..5 {
        let begin = Instant::now();
        last = work();
        slowest = slowest.max(begin.elapsed());
    }
    report(what, limit_ms, slowest);
    last
}

fn report(what: &str, limit_ms: u64, took: Duration) {
    println!("{what:<58} {:>9.2} ms", took.as_secs_f64() * 1000.0);
    assert!(took < Duration::from_millis(limit_ms), "{what}: {took:?}");
}

#[test]
#[ignore = "builds a store of 500,000 phrases"]
fn a_big_store_is_quick() {
    let mut rng = fastrand::Rng::with_seed(1);
    let vocabulary: Vec<String> = (0..VOCABULARY).map(word).collect();
    let folder = tempfile::tempdir().unwrap();
    let mut store = AmbientStore::open(folder.path()).unwrap();
    let sync = |store: &AmbientStore, how: &str| {
        store.conn.pragma_update(None, "synchronous", how).unwrap();
    };
    sync(&store, "OFF");
    let begin = Instant::now();
    for day in 0..DAYS {
        for n in 0..A_DAY {
            let at = start() + TimeDelta::days(day) + TimeDelta::seconds(n * 10);
            add(&mut store, &mut rng, &vocabulary, at);
        }
        if day == 0 {
            measure(&mut store, "one day", &vocabulary, 1);
            sync(&store, "OFF");
        }
    }
    println!("built in {:?}", begin.elapsed());
    let size = std::fs::metadata(folder.path().join(DATABASE_FILE)).unwrap();
    println!("database: {} MB", size.len() / 1_000_000);

    drop(store);
    let begin = Instant::now();
    let mut store = AmbientStore::open(folder.path()).unwrap();
    report("open", 500, begin.elapsed());
    let begin = Instant::now();
    let recovered = store.recover(None, |_| None).unwrap();
    assert!(recovered.erased);
    report("recover, no files", 2_000, begin.elapsed());
    measure(&mut store, "500,000 phrases", &vocabulary, DAYS);

    // One phrase, from the middle of a full week.
    sync(&store, "FULL");
    let day = start() + TimeDelta::days(50);
    let some = store
        .read(day.to_utc(), day.to_utc() + TimeDelta::minutes(1))
        .unwrap();
    let begin = Instant::now();
    let what = What::Items(&[Item::Phrase(some.phrases[0].id)]);
    let now = start().to_utc() + TimeDelta::days(DAYS);
    let deletion = store.delete(what, now).unwrap().unwrap();
    report("delete one phrase (hide)", 500, begin.elapsed());
    let begin = Instant::now();
    assert!(store.erase(deletion.id).unwrap().finished);
    report("erase one phrase", 10_000, begin.elapsed());
    let begin = Instant::now();
    let what = What::Range(day.to_utc(), day.to_utc() + TimeDelta::days(1));
    let deletion = store.delete(what, now).unwrap().unwrap();
    report("delete a day (hide)", 2_000, begin.elapsed());
    let begin = Instant::now();
    assert!(store.erase(deletion.id).unwrap().finished);
    report("erase a day", 10_000, begin.elapsed());
    let keep = Keep {
        text: KeepFor::Days(30),
        audio: KeepFor::Forever,
    };
    let begin = Instant::now();
    assert!(store.keep(keep, now).unwrap().finished);
    report("keep 30 of 100 days", 60_000, begin.elapsed());
    let begin = Instant::now();
    let tomorrow = now + TimeDelta::days(1);
    assert!(store.keep(keep, tomorrow).unwrap().finished);
    report("keep 30 days, the day after", 10_000, begin.elapsed());
}

fn add(store: &mut AmbientStore, rng: &mut fastrand::Rng, words: &[String], at: Moment) {
    let phrase = NewPhrase {
        uuid: Uuid::from_u128(rng.u128(..)),
        source: Source::Room,
        started_at: at,
        ended_at: at.to_utc() + TimeDelta::seconds(8),
        arrives: Arrival::Pending,
        audio: None,
    };
    let Added::Kept(id) = store.add_phrase(&phrase).unwrap() else {
        panic!()
    };
    let text = Outcome::Text(say(rng, words));
    assert!(store.finish_phrase(id, &text).unwrap());
}

fn measure(store: &mut AmbientStore, size: &str, words: &[String], days: i64) {
    println!("-- {size}");
    let from = start().to_utc() + TimeDelta::days(days - 1);
    let day = time("read a day of 5,000 phrases", 1_000, || {
        store.read(from, from + TimeDelta::days(1)).unwrap()
    });
    assert_eq!(day.phrases.len() as i64, A_DAY);
    assert!(day.phrases.iter().all(|phrase| phrase.text.is_some()));
    let search = |words: &str| {
        store
            .search(&Search {
                words,
                from: None,
                to: None,
                private: true,
                limit: 20,
            })
            .unwrap()
    };
    let common = format!("{} {}", words[0], words[1]);
    assert_eq!(
        time("search two common words", 1_000, || search(&common)).len(),
        20
    );
    time("search a rare word", 1_000, || {
        search(&words[VOCABULARY - 7])
    });
    assert!(time("search a word nobody said", 1_000, || search("zzz")).is_empty());
    assert_eq!(time("search one letter", 2_000, || search("w")).len(), 20);
    time("the most recent conversation", 100, || {
        store.recent_conversation().unwrap().unwrap()
    });
    time("how far behind", 100, || {
        store.behind(start().to_utc()).unwrap()
    });

    store
        .conn
        .pragma_update(None, "synchronous", "FULL")
        .unwrap();
    // Another seed each time, or the phrases would be the same ones.
    let mut rng = fastrand::Rng::with_seed(1 + days as u64);
    let mut next = start() + TimeDelta::days(days - 1) + TimeDelta::hours(15);
    time(
        "store a phrase and its text, synced to the disk",
        1_000,
        || {
            next += TimeDelta::seconds(10);
            add(store, &mut rng, words, next);
        },
    );
}
