//! What a delete in History does to the Timeline, in a whole engine: only
//! what the user asked for, only the copies, and nothing by a timer.

use std::collections::HashSet;

use super::*;
use crate::{
    ambient::copies::{copies, erase_copies, Copied},
    data_hygiene,
    settings::DeleteFromTimelineToo,
};

impl Bench {
    /// Two dictations and a note while listening, and talk in the room.
    /// Gives their ids in History, oldest first.
    fn busy_morning(&self) -> Vec<String> {
        self.listen();
        self.core().listening().toggle();
        until("it listens", || self.room.is_open());
        for (intent, text) in [
            (Intent::Toggle, "Turn left at the light."),
            (Intent::Toggle, "The gate code is on the fridge."),
            (Intent::ToggleNote, "Buy wood screws."),
        ] {
            self.dictate(intent, text, |_| self.room.sounds(true, 1.0));
        }
        until("the room is heard", || {
            self.room.sounds(true, 0.8);
            self.room.sounds(false, 1.5);
            !self.timeline().phrases.is_empty()
        });
        until("the copies are there", || self.copied().len() == 3);
        let ids = self.copied();
        assert!(ids.iter().all(|id| self.in_history(id)));
        ids
    }

    /// The entries of History the Timeline has a copy of, oldest first.
    fn copied(&self) -> Vec<String> {
        let dictations = self.timeline().dictations;
        dictations.into_iter().map(|d| d.history_id).collect()
    }

    fn phrases(&self) -> usize {
        self.timeline().phrases.len()
    }

    fn in_history(&self, id: &str) -> bool {
        let db = self.core().backend().db().unwrap();
        db.get_transcript_by_id(id).unwrap().is_some()
    }

    /// The audio of listening's own.
    fn sounds_kept(&self) -> HashSet<PathBuf> {
        fn walk(folder: &Path, files: &mut HashSet<PathBuf>) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, files);
                } else {
                    files.insert(path);
                }
            }
        }
        let mut files = HashSet::new();
        walk(&self.folder().join("audio"), &mut files);
        files
    }
}

/// The copy goes for good, with its words, its place in the search and its
/// audio. Nothing else on the Timeline does.
#[test]
fn a_copy_goes_with_its_entry_and_nothing_else_does() {
    let bench = Bench::new();
    let core = bench.core();
    let ids = bench.busy_morning();
    let phrases = bench.phrases();
    let found = copies(core, &ids).unwrap();
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|copy| copy.has_audio), "{found:?}");
    let unknown = ["never-heard-of".to_string()];
    assert_eq!(copies(core, &unknown).unwrap(), Vec::<Copied>::new());

    // Still in History: its copy stays, whatever is asked here.
    assert_eq!(erase_copies(core, &ids).unwrap(), 0);
    assert_eq!(bench.copied(), ids);

    // A delete in History alone never touches it.
    data_hygiene::delete_transcripts(core, &ids[..1]).unwrap();
    assert_eq!(bench.copied(), ids);
    let copy = bench.timeline().dictations.remove(0);
    let audio: Vec<_> = copy.audio.iter().map(|a| bench.folder().join(a)).collect();
    assert!(!audio.is_empty() && audio.iter().all(|file| file.is_file()));

    // Only that of the one that is gone there, though all are named.
    assert_eq!(erase_copies(core, &ids).unwrap(), 1);
    assert_eq!(bench.copied(), ids[1..]);
    assert!(audio.iter().all(|file| !file.exists()));
    let engine = core.listening().engine().unwrap();
    let found = |words: &str| {
        let search = scribe_ambient::store::Search {
            words,
            from: None,
            to: None,
            private: true,
            limit: 10,
        };
        engine.search(&search).unwrap().len()
    };
    assert_eq!((found("light"), found("fridge")), (0, 1));
    drop(engine);
    assert!(bench.phrases() >= phrases, "the talk stays");
    assert_eq!(copies(core, &ids).unwrap().len(), 2);
    assert_eq!(erase_copies(core, &ids).unwrap(), 0);

    // Only the audio in History: the copy keeps its own.
    data_hygiene::delete_audio(core.backend(), &ids[1..2]).unwrap();
    let still = copies(core, &ids[1..2]).unwrap();
    assert!(still.len() == 1 && still[0].has_audio);
}

/// Clearing History and its timers leave the Timeline as it is, also when the
/// setting says Always.
#[test]
fn clearing_and_the_timers_leave_the_timeline_alone() {
    let bench = Bench::new();
    let core = bench.core();
    let ids = bench.busy_morning();
    bench.change_settings(|settings| {
        settings.delete_from_timeline_too = DeleteFromTimelineToo::Always;
    });
    core.listening().toggle();
    until("it stopped", || !bench.room.is_open());
    until("the last talk is stored", || {
        let before = (bench.phrases(), bench.sounds_kept());
        thread::sleep(Duration::from_millis(500));
        before == (bench.phrases(), bench.sounds_kept())
    });
    let (phrases, files) = (bench.phrases(), bench.sounds_kept());
    let unchanged = |after: &str| {
        assert_eq!(bench.copied(), ids, "{after}");
        assert_eq!(bench.phrases(), phrases, "{after}");
        assert_eq!(bench.sounds_kept(), files, "{after}");
    };

    let now = Utc::now();
    data_hygiene::delete_dictation_audio_confirmed(core.backend(), now).unwrap();
    data_hygiene::delete_notes_audio_confirmed(core.backend(), now).unwrap();
    unchanged("the audio is cleared");

    // Every dictation is past its time, and the timer takes them.
    let db = core.backend().db().unwrap();
    db.enforce_history_retention(Some(0)).unwrap();
    drop(db);
    let left: Vec<_> = ids.iter().map(|id| bench.in_history(id)).collect();
    assert_eq!(left, [false, false, true]);
    unchanged("the timer ran");

    data_hygiene::clear_history(core.backend()).unwrap();
    data_hygiene::clear_notes(core.backend()).unwrap();
    assert!(ids.iter().all(|id| !bench.in_history(id)));
    unchanged("everything is cleared");
}

#[test]
fn without_the_setup_there_is_nothing_to_ask_or_erase() {
    let bench = Bench::new();
    let core = bench.core();
    bench.dictate(Intent::Toggle, "Turn left at the light.", |_| {});
    let db = core.backend().db().unwrap();
    let ids = [db.get_last_transcript().unwrap().unwrap().id];
    drop(db);
    assert_eq!(copies(core, &ids).unwrap(), Vec::<Copied>::new());
    data_hygiene::delete_transcripts(core, &ids).unwrap();
    assert_eq!(erase_copies(core, &ids).unwrap(), 0);
    assert!(!bench.folder().exists());
}

/// Set up, but it could not be opened: that is told.
#[test]
fn a_timeline_that_is_not_open_is_an_error() {
    let bench = Bench::new();
    let core = bench.core();
    bench.dictate(Intent::Toggle, "Turn left at the light.", |_| {});
    bench.change_settings(|settings| settings.listening_set_up = true);
    let db = core.backend().db().unwrap();
    let ids = [db.get_last_transcript().unwrap().unwrap().id];
    drop(db);
    let code = "listening_not_open";
    assert_eq!(copies(core, &ids).unwrap_err().code, code);
    // Nothing went in History, so there is nothing to do here.
    assert_eq!(erase_copies(core, &ids).unwrap(), 0);
    data_hygiene::delete_transcripts(core, &ids).unwrap();
    assert_eq!(erase_copies(core, &ids).unwrap_err().code, code);
}
