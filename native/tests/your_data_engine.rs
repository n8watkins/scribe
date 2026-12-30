//! The Your data page's real engine (`CoreYourData`) on the real engine
//! started headless in a temporary folder, for what it may delete: a shorter
//! time for text or for audio asks first, with the real numbers; an older
//! install's audio stays when its text's time changes; "All audio" takes the
//! recordings and no text; and a restored history older than the window is
//! still there after the next dictation, or goes as the person chose. The
//! file dialogs are left to the Windows proof.

use std::path::Path;
use std::sync::{Arc, Mutex, Once};

use scribe_core::{core::Core, export, host::Flavor, transcript::Transcript};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::your_data::{
        YourDataController,
        engine::{
            AudioRetention, Change, CoreYourData, OlderEntries, PastWindow, YourDataEngine,
            preview_backup,
        },
    },
    state::ShellState,
};

fn start(root: &Path) -> Core {
    let host = Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            Flavor::Stable,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    engine::start(host).expect("the engine starts")
}

fn aged(text: &str, days: i64) -> Transcript {
    let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
    entry.created_at -= chrono::Duration::days(days);
    entry
}

fn dictations(core: &Core) -> u32 {
    let db = core.backend().db().unwrap();
    db.search_dictation_transcripts(1, 0).unwrap().total
}

#[test]
fn a_shorter_window_deletes_only_once_agreed() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    page.start();
    page.set(Change::KeepDictations(None));
    page.wait_jobs();
    let clip = dir.path().join("data/clips/old.wav");
    std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
    std::fs::write(&clip, b"RIFF").unwrap();
    for day in 0..10 {
        let mut old = aged("old", 10 + day);
        old.audio_path = (day == 0).then(|| clip.to_string_lossy().into_owned());
        let db = core.backend().db().unwrap();
        db.save_last_transcript(&old).unwrap();
    }

    page.set(Change::KeepDictations(Some(7)));
    page.wait_jobs();
    assert_eq!(dictations(&core), 10, "nothing deleted yet");
    let shorter = page.take_shorter().expect("asked first");
    assert_eq!(
        shorter.past,
        PastWindow {
            entries: 10,
            recordings: 1
        }
    );
    let stored = || {
        let db = core.backend().db().unwrap();
        db.get_settings().unwrap().history_retention_days
    };
    assert_eq!(stored(), None);

    page.set_confirmed(shorter.change, || {});
    page.wait_jobs();
    assert_eq!((dictations(&core), stored()), (0, Some(7)));
    assert!(!clip.exists());

    // Nothing older than a longer window: stored without a question.
    page.set(Change::KeepDictations(None));
    page.set(Change::KeepDictations(None));
    page.wait_jobs();
    page.set(Change::KeepDictations(Some(30)));
    page.wait_jobs();
    assert!(page.take_shorter().is_none());
    assert_eq!(stored(), Some(30));
    core.shutdown();
}

/// Writes a recording of `bytes` bytes, last written `days` days ago.
fn recording(path: &Path, bytes: usize, days: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = std::fs::File::create(path).unwrap();
    std::io::Write::write_all(&mut file, &vec![0; bytes]).unwrap();
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    file.set_modified(std::time::SystemTime::now() - day * days)
        .unwrap();
}

/// A dictation and a note, each 20 days old with a recording, and a failed
/// recording: how much each takes, and what is left of them. The clean-up
/// each start runs in the background takes none of them: it knows the
/// entries before their files are there, and the defaults keep audio 30 days.
struct Kept {
    dictation: Transcript,
    note: Transcript,
    failed: std::path::PathBuf,
}

impl Kept {
    fn on(core: &Core) -> Kept {
        let dirs = core.backend().dirs().clone();
        let clip = |name: &str| dirs.clips().join(name);
        let path = |name: &str| Some(clip(name).to_string_lossy().into_owned());
        let mut dictation = aged("a dictation", 20);
        dictation.audio_path = path("dictation.wav");
        let mut note = aged("a note", 20);
        note.is_note = true;
        note.audio_path = path("note.wav");
        let db = core.backend().db().unwrap();
        db.save_last_transcript(&dictation).unwrap();
        db.save_note_transcript(&note).unwrap();
        drop(db);
        recording(&clip("dictation.wav"), 4_000, 20);
        recording(&clip("note.wav"), 500, 20);
        let failed = dirs.failed_recordings().join("failed.wav");
        recording(&failed, 60, 20);
        Kept {
            dictation,
            note,
            failed,
        }
    }

    /// Whether the dictation's text and audio, the note's, and the failed
    /// recording are there.
    fn left(&self, core: &Core) -> [bool; 5] {
        let db = core.backend().db().unwrap();
        let there = |entry: &Transcript| {
            let stored = db.get_transcript_by_id(&entry.id).unwrap();
            let file = Path::new(entry.audio_path.as_ref().unwrap()).exists();
            let named = stored.as_ref().is_some_and(|t| t.audio_path.is_some());
            assert_eq!(
                file, named,
                "an entry names its recording while it is there"
            );
            (stored.is_some(), file)
        };
        let (dictation, note) = (there(&self.dictation), there(&self.note));
        [
            dictation.0,
            dictation.1,
            note.0,
            note.1,
            self.failed.exists(),
        ]
    }
}

/// The settings of an install from before audio had its own time, with
/// dictations kept `days`.
fn make_old(core: &Core, days: Option<u16>) {
    let db = core.backend().db().unwrap();
    let mut settings = db.get_settings().unwrap();
    settings.history_retention_days = days;
    settings.notes_retention_days = None;
    settings.history_audio_retention_days = AudioRetention::WithHistory;
    settings.notes_audio_retention_days = AudioRetention::WithHistory;
    db.save_settings(&settings).unwrap();
}

/// Text kept longer on an older install: its audio keeps the time it was
/// shown with, and audio already past nothing is not deleted by it.
#[test]
fn an_older_installs_audio_stays_when_its_text_is_kept_longer() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    make_old(&core, Some(90));
    let kept = Kept::on(&core);
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    page.start();
    page.wait_idle();
    let shown = page.model().settings.windows();
    assert_eq!(
        (shown.dictation_audio, shown.note_audio),
        (Some(90), Some(90))
    );
    page.set(Change::KeepDictations(None));
    page.wait_idle();
    assert!(page.take_shorter().is_none(), "nothing gets shorter");
    let stored = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(stored.history_retention_days, None);
    assert_eq!(
        stored.history_audio_retention_days,
        AudioRetention::Days(90)
    );
    assert_eq!(stored.notes_audio_retention_days, AudioRetention::Days(90));
    assert_eq!(kept.left(&core), [true; 5]);
    core.shutdown();
}

/// Each audio time asks with the recordings it would delete, deletes only
/// those once agreed, and keeps every text.
#[test]
fn a_shorter_audio_time_deletes_recordings_and_no_text() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    make_old(&core, Some(90));
    let kept = Kept::on(&core);
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    page.start();
    page.wait_idle();
    for (change, recordings, left) in [
        (
            Change::KeepNoteAudio(Some(7)),
            1,
            [true, true, true, false, true],
        ),
        // The dictation's and the failed one.
        (
            Change::KeepDictationAudio(Some(7)),
            2,
            [true, false, true, false, false],
        ),
    ] {
        let before = kept.left(&core);
        page.set(change);
        page.wait_idle();
        let shorter = page.take_shorter().expect("asked first");
        let entries = 0;
        assert_eq!(
            shorter.past,
            PastWindow {
                entries,
                recordings
            },
            "{change:?}"
        );
        assert_eq!(kept.left(&core), before, "nothing deleted yet");
        page.set_confirmed(change, || ());
        page.wait_idle();
        assert_eq!(kept.left(&core), left, "{change:?}");
    }
    core.shutdown();
}

/// "All audio": the dictation's recording and the failed one go; both texts
/// stay, and so does the note's recording. The sizes follow.
#[test]
fn all_audio_keeps_every_text_and_the_notes_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    make_old(&core, None);
    let kept = Kept::on(&core);
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    page.start();
    page.wait_idle();
    let sizes = page.model().sizes.expect("measured").storage;
    assert_eq!(sizes.dictation_audio.bytes, 4_000);
    assert_eq!(sizes.note_audio.bytes, 500);
    assert_eq!(sizes.failed_recordings.bytes, 60);
    assert!(sizes.text.bytes > 0, "the database");
    page.delete_audio(|ok| assert!(ok));
    page.wait_idle();
    assert_eq!(kept.left(&core), [true, false, true, true, false]);
    let sizes = page.model().sizes.unwrap().storage;
    assert_eq!(sizes.dictation_audio.bytes, 0);
    assert_eq!(sizes.note_audio.bytes, 500);
    assert_eq!(sizes.failed_recordings.bytes, 0);
    core.shutdown();
}

/// "Clear history" takes the time of the confirm along: what is dictated
/// between the confirm and the clear's own turn stays.
#[test]
fn a_clear_leaves_what_was_dictated_after_the_confirm() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let save = |text: &str| {
        let new = aged(text, 0);
        let db = core.backend().db().unwrap();
        db.save_last_transcript(&new).unwrap();
        new.id
    };
    save("before the confirm");
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    // The first change the confirm makes, before the clear starts.
    let (new, once) = (Arc::new(Mutex::new(None)), Once::new());
    page.on_change({
        let (core, new) = (core.clone(), new.clone());
        move || {
            once.call_once(|| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let made = aged("after the confirm", 0);
                let db = core.backend().db().unwrap();
                db.save_last_transcript(&made).unwrap();
                *new.lock().unwrap() = Some(made.id);
            });
        }
    });
    page.clear_history(false, |ok| assert!(ok));
    page.wait_jobs();
    let new = new.lock().unwrap().take().unwrap();
    assert_eq!(dictations(&core), 1);
    let last = core.backend().last_transcript().unwrap().unwrap();
    assert_eq!(last.id, new, "the last transcript too");
    core.shutdown();
}

/// "Clear history" keeps the usage stats unless they are chosen in its
/// dialog, and the switch is stored.
#[test]
fn the_usage_stats_go_only_when_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    rusqlite::Connection::open(dir.path().join("data/scribe.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO daily_totals (day, kind, name, amount) VALUES ('2026-12-01', 'words', '', 120)",
            [],
        )
        .unwrap();
    let words = || {
        let stats = scribe_core::usage_stats::read(&core).unwrap();
        stats.totals.iter().map(|t| t.amount).sum::<u64>()
    };
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    page.start();
    page.wait_jobs();
    page.clear_history(false, |ok| assert!(ok));
    page.wait_jobs();
    assert_eq!(words(), 120, "kept");
    page.clear_history(true, |ok| assert!(ok));
    page.wait_jobs();
    assert_eq!(words(), 0, "chosen");
    page.set(Change::KeepUsageStats(false));
    page.wait_jobs();
    assert!(!scribe_core::usage_stats::read(&core).unwrap().on);
    core.shutdown();
}

#[test]
fn a_restored_history_stays_or_goes_as_chosen() {
    for (choice, left, window) in [
        (OlderEntries::KeepForever, 11, None),
        (OlderEntries::FollowWindow, 1, Some(30)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let core = start(dir.path());
        let page = CoreYourData(core.clone());
        page.set(Change::KeepDictations(Some(30))).unwrap();
        let old: Vec<Transcript> = (0..10).map(|day| aged("restored", 40 + day)).collect();
        let file = dir.path().join("export.json");
        std::fs::write(&file, export::to_json(&old)).unwrap();

        let chosen = preview_backup(&core, &file).unwrap();
        assert_eq!((chosen.older.dictations, chosen.older.notes), (10, 0));
        assert_eq!(chosen.older.keep_dictations, Some(30));
        let report = page
            .restore(&chosen.file.path, false, &chosen.file.fingerprint, choice)
            .unwrap();
        assert_eq!((report.imported, dictations(&core)), (10, 10));

        {
            let db = core.backend().db().unwrap();
            db.save_last_transcript(&aged("the next dictation", 0))
                .unwrap();
        }
        assert_eq!(dictations(&core), left, "{choice:?}");
        assert_eq!(
            page.settings().unwrap().keep_dictations,
            window,
            "{choice:?}"
        );
        core.shutdown();
    }
}
