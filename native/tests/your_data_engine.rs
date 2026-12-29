//! The Your data page's real engine (`CoreYourData`) on the real engine
//! started headless in a temporary folder, for what it may delete: a shorter
//! "Keep dictations for" asks first, with the real numbers, and a restored
//! history older than the window is still there after the next dictation, or
//! goes as the person chose. The file dialogs are left to the Windows proof.

use std::path::Path;
use std::sync::{Arc, Mutex, Once};

use scribe_core::{core::Core, export, host::Flavor, transcript::Transcript};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::your_data::{
        YourDataController,
        engine::{Change, CoreYourData, OlderEntries, PastWindow, YourDataEngine, preview_backup},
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
    page.clear_history(|ok| assert!(ok));
    page.wait_jobs();
    let new = new.lock().unwrap().take().unwrap();
    assert_eq!(dictations(&core), 1);
    let last = core.backend().last_transcript().unwrap().unwrap();
    assert_eq!(last.id, new, "the last transcript too");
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
