//! That erased words are in no file, whatever the store looked like and
//! wherever the erase was cut off, by reading the bytes of every file.
//!
//! What gets deleted is made of the letters in `GONE` only, and nothing else
//! has two of them in a row, so any run of them is a leftover.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use chrono::TimeDelta;
use uuid::Uuid;

use crate::*;

const GONE: &[u8] = b"qxzjvk";
const STAYS: &[u8] = b"abcdefghilmnoprstuwy";

/// The runs of `GONE` letters in every file below `folder`, with the file.
fn leftovers(folder: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(leftovers(&path));
            continue;
        }
        // The log's index has numbers only, and is locked on Windows.
        if path.to_string_lossy().ends_with("-shm") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        for run in bytes.split(|byte| !GONE.contains(&byte.to_ascii_lowercase())) {
            if run.len() >= 5 {
                found.push((name.clone(), String::from_utf8_lossy(run).into_owned()));
            }
        }
    }
    found
}

fn words(rng: &mut fastrand::Rng, letters: &[u8], count: usize) -> String {
    let word = |rng: &mut fastrand::Rng| -> String {
        (0..rng.usize(9..15))
            .map(|_| char::from(letters[rng.usize(..letters.len())]))
            .collect()
    };
    (0..count).map(|_| word(rng)).collect::<Vec<_>>().join(" ")
}

fn start() -> Moment {
    "2026-12-01T08:00:00-08:00".parse().unwrap()
}

/// A store with a mix of everything, and what must survive in it.
struct World {
    /// Before the folder: Windows removes no file that is open.
    store: AmbientStore,
    folder: tempfile::TempDir,
    /// The items to delete, and stretches of time.
    doomed: Vec<Item>,
    ranges: Vec<(Moment, Moment)>,
    stays: BTreeMap<Item, String>,
    kept_files: Vec<String>,
}

impl World {
    fn new(seed: u64, phrases: usize) -> Self {
        let mut rng = fastrand::Rng::with_seed(seed);
        let folder = tempfile::tempdir().unwrap();
        let store = AmbientStore::open(folder.path()).unwrap();
        // Thousands of small writes: no need to wait for the disk here.
        store
            .conn
            .pragma_update(None, "synchronous", "OFF")
            .unwrap();
        let mut world = Self {
            folder,
            store,
            doomed: Vec::new(),
            ranges: Vec::new(),
            stays: BTreeMap::new(),
            kept_files: Vec::new(),
        };
        // Six weeks, a phrase every now and then, taken in out of order.
        let mut slots: Vec<i64> = (0..phrases as i64).collect();
        for near in slots.chunks_mut(40) {
            rng.shuffle(near);
        }
        let minutes_apart = 6 * 7 * 24 * 60 / phrases as i64;
        let when = |slot: i64| start() + TimeDelta::minutes(slot * minutes_apart);
        let from = rng.i64(0..phrases as i64 - 20);
        world
            .ranges
            .push((when(from), when(from + 12) + TimeDelta::seconds(1)));
        for slot in slots {
            let in_range = (from..=from + 12).contains(&slot);
            let gone = in_range || rng.f32() < 0.2;
            world.add(&mut rng, when(slot), gone, in_range);
        }
        world
    }

    fn add(&mut self, rng: &mut fastrand::Rng, at: Moment, gone: bool, in_range: bool) {
        let letters = if gone { GONE } else { STAYS };
        let count = if rng.u8(..20) == 0 {
            600 // Longer than a page, so it has pages of its own.
        } else {
            rng.usize(1..25)
        };
        let mut text = words(rng, letters, count);
        let uuid = Uuid::from_u128(rng.u128(..));
        let audio = audio_path(at, uuid, "opus");
        let file = self.folder.path().join(&audio);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &text).unwrap();
        let ended_at = at.to_utc() + TimeDelta::seconds(rng.i64(1..25));
        let dictated = rng.u8(..8) == 0;
        let phrase = NewPhrase {
            uuid,
            source: Source::Room,
            started_at: at,
            ended_at,
            arrives: if dictated {
                Arrival::Held
            } else {
                Arrival::Pending
            },
            audio: Some(audio.clone()),
        };
        let Added::Kept(id) = self.store.add_phrase(&phrase).unwrap() else {
            panic!()
        };
        let mut item = Item::Phrase(id);
        let mut shown = true;
        if dictated {
            let dictation = NewDictation {
                history_id: uuid.to_string(),
                saved_as: SavedAs::Text,
                started_at: at,
                ended_at,
                text: text.clone(),
            };
            let Added::Kept(id) = self.store.cover(&dictation, &[id]).unwrap() else {
                panic!()
            };
            item = Item::Dictation(id);
        } else if rng.u8(..10) == 0 {
            let made_up = Outcome::Filtered(text.clone());
            assert!(self.store.finish_phrase(id, &made_up).unwrap());
            shown = false;
        } else {
            let said = Outcome::Text(text.clone());
            assert!(self.store.finish_phrase(id, &said).unwrap());
        }
        for _ in 0..[0, 0, 0, 1, 3][rng.usize(..5)] {
            text = words(rng, letters, 12);
            self.store.edit(item, &text).unwrap();
            shown = true;
        }
        if let (Item::Phrase(id), true, 0) = (item, shown, rng.u8(..3)) {
            // Several to a conversation is rare here, so each is its own.
            let talk = self.store.phrase(id).unwrap().unwrap().conversation;
            let title = words(rng, letters, 2);
            self.store
                .set_title(talk.unwrap(), &title, TitleBy::Scribe)
                .unwrap();
        }
        if !gone {
            self.kept_files.push(audio);
            if shown {
                self.stays.insert(item, text);
            }
        } else if !in_range {
            self.doomed.push(item);
        }
    }

    fn check(&self, store: &AmbientStore, folder: &Path) {
        assert_eq!(leftovers(folder), []);
        for letter in GONE {
            let found = store
                .search(&Search {
                    words: &char::from(*letter).to_string(),
                    from: None,
                    to: None,
                    private: true,
                    limit: 10,
                })
                .unwrap();
            assert_eq!(found, []);
        }
        let all = store
            .read(
                start().to_utc() - TimeDelta::days(1),
                start().to_utc() + TimeDelta::days(60),
            )
            .unwrap();
        let mut left: BTreeMap<Item, String> = all
            .phrases
            .into_iter()
            .filter_map(|phrase| Some((Item::Phrase(phrase.id), phrase.text?)))
            .collect();
        left.extend(
            all.dictations
                .into_iter()
                .map(|dictation| (Item::Dictation(dictation.id), dictation.text)),
        );
        assert_eq!(left, self.stays);
        for (item, text) in self.stays.iter().take(20) {
            let first = text.split(' ').next().unwrap();
            let found = store
                .search(&Search {
                    words: first,
                    from: None,
                    to: None,
                    private: true,
                    limit: 10,
                })
                .unwrap();
            assert!(found.iter().any(|found| found.item == *item), "{first}");
        }
        for file in &self.kept_files {
            assert!(folder.join(file).exists(), "{file}");
        }
        let check: String = store
            .conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(check, "ok");
    }
}

#[test]
fn deleted_words_are_in_no_file() {
    for seed in 0..6 {
        let mut world = World::new(seed, 300);
        // Otherwise the test would find nothing anywhere.
        assert!(leftovers(world.folder.path()).len() > 300);
        let now = start().to_utc() + TimeDelta::days(90);
        let mut deletions = Vec::new();
        for (from, to) in world.ranges.clone() {
            let what = What::Range(from.to_utc(), to.to_utc());
            deletions.push(world.store.delete(what, now).unwrap().unwrap().id);
        }
        // In several goes, so that weeks are written again more than once.
        for items in world.doomed.clone().chunks(15) {
            let deletion = world.store.delete(What::Items(items), now).unwrap();
            deletions.push(deletion.unwrap().id);
        }
        for deletion in deletions {
            assert!(world.store.erase(deletion).unwrap().finished);
        }
        world.check(&world.store, world.folder.path());
    }
}

/// Titles and draft names are in small tables of their own. Set in any order,
/// they make SQLite move rows between pages, which leaves copies behind.
#[test]
fn deleted_titles_and_draft_names_are_in_no_file() {
    let mut rng = fastrand::Rng::with_seed(5);
    let folder = tempfile::tempdir().unwrap();
    let mut store = AmbientStore::open(folder.path()).unwrap();
    store
        .conn
        .pragma_update(None, "synchronous", "OFF")
        .unwrap();
    let mut talks = Vec::new();
    for hour in 0..1600 {
        let at = start() + TimeDelta::hours(hour);
        let phrase = NewPhrase {
            uuid: Uuid::from_u128(rng.u128(..)),
            source: Source::Room,
            started_at: at,
            ended_at: at.to_utc(),
            arrives: Arrival::Pending,
            audio: None,
        };
        let Added::Kept(id) = store.add_phrase(&phrase).unwrap() else {
            panic!()
        };
        talks.push((id, rng.u8(..4) == 0));
    }
    rng.shuffle(&mut talks);
    let mut drafts = Vec::new();
    for (id, gone) in &talks {
        let letters = if *gone { GONE } else { STAYS };
        let talk = store.phrase(*id).unwrap().unwrap().conversation.unwrap();
        let count = rng.usize(1..30);
        let title = words(&mut rng, letters, count);
        store.set_title(talk, &title, TitleBy::Hand).unwrap();
        if rng.u8(..8) == 0 {
            let item = [Item::Phrase(*id)];
            let draft = store.add_draft(&title, "", at_noon(), &item).unwrap();
            if *gone {
                drafts.push(draft);
            }
        }
    }
    assert!(!leftovers(folder.path()).is_empty());

    let gone = talks.iter().filter(|(_, gone)| *gone);
    let gone: Vec<Item> = gone.map(|(id, _)| Item::Phrase(*id)).collect();
    let deletion = store.delete(What::Items(&gone), at_noon()).unwrap();
    assert!(store.erase(deletion.unwrap().id).unwrap().finished);
    for draft in drafts {
        store.forget_draft(draft).unwrap();
    }
    assert!(store.drafts_to_settle().unwrap().is_empty());
    assert_eq!(leftovers(folder.path()), []);
    for (id, gone) in talks {
        let talk = store.phrase(id).unwrap().and_then(|it| it.conversation);
        assert_eq!(talk.is_none(), gone);
        if let Some(talk) = talk {
            assert!(store.conversation(talk).unwrap().unwrap().title.is_some());
        }
    }
}

fn at_noon() -> chrono::DateTime<Utc> {
    start().to_utc() + TimeDelta::days(90)
}

/// The folder as a crash would leave it. Not the log's index, which SQLite
/// makes again after one.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &to);
        } else if !path.to_string_lossy().ends_with("-shm") {
            std::fs::copy(&path, &to).unwrap();
        }
    }
}

#[test]
fn a_crash_at_any_step_of_a_deletion_brings_nothing_back() {
    let mut world = World::new(77, 80);
    // From here the log only grows, so it can be cut at any point below.
    assert!(world.store.empty_log().unwrap());
    world
        .store
        .conn
        .pragma_update(None, "wal_autocheckpoint", 0)
        .unwrap();
    let now = start().to_utc() + TimeDelta::days(90);
    let (from, to) = world.ranges[0];
    let what = What::Range(from.to_utc(), to.to_utc());
    let range = world.store.delete(what, now).unwrap().unwrap().id;
    let items = world.doomed.clone();
    let deletion = world.store.delete(What::Items(&items), now).unwrap();
    let deletion = deletion.unwrap().id;

    let log = world.folder.path().join(format!("{DATABASE_FILE}-wal"));
    let asked = std::fs::metadata(&log).unwrap().len();
    let crashes = Rc::new(RefCell::new(Vec::new()));
    let folder = world.folder.path().to_path_buf();
    let crash = {
        let crashes = Rc::clone(&crashes);
        move |step: &'static str| {
            let crash = tempfile::tempdir().unwrap();
            copy(&folder, crash.path());
            crashes.borrow_mut().push((step.to_string(), crash));
        }
    };
    crash("asked");
    world.store.on_step = Some(Box::new(crash));
    assert!(world.store.erase(range).unwrap().finished);
    assert!(world.store.erase(deletion).unwrap().finished);
    world.store.on_step = None;

    // And in the middle of writing the log.
    let mut crashes = Rc::try_unwrap(crashes).ok().unwrap().into_inner();
    let steps: Vec<&str> = crashes[..8].iter().map(|(step, _)| step.as_str()).collect();
    assert_eq!(
        steps,
        [
            "asked",
            "listed",
            "rows gone",
            "words gone",
            "committed",
            "log empty",
            "files gone",
            "finished"
        ]
    );
    let written = crashes[4].1.path().join(format!("{DATABASE_FILE}-wal"));
    let written = std::fs::metadata(written).unwrap().len();
    assert!(written > asked);
    for part in 1..6 {
        let torn = tempfile::tempdir().unwrap();
        copy(crashes[4].1.path(), torn.path());
        std::fs::OpenOptions::new()
            .write(true)
            .open(torn.path().join(format!("{DATABASE_FILE}-wal")))
            .unwrap()
            .set_len(asked + (written - asked) * part / 6)
            .unwrap();
        crashes.push((format!("log torn at {part} of 6"), torn));
    }

    for (step, crash) in &crashes {
        println!("crash at: {step}");
        let mut store = AmbientStore::open(crash.path()).unwrap();
        let recovered = store
            .recover(None, |stray| panic!("{} came back", stray.path))
            .unwrap();
        assert!(recovered.erased, "{step}");
        world.check(&store, crash.path());
    }
}
