//! The rule every settings page follows (`pages::settings_sync`) rests on
//! one promise of the real engine: a save's `SettingsChanged` event reaches
//! the page before the save's answer does. Here on the real engine, started
//! headless in a temporary folder as `main` starts it, with the Your data
//! page listening to the shell's events as the window wires it: for a save,
//! and for a retention change the engine stores and announces and then
//! answers with an error (applying the new window to History fails), where
//! the page must show what was stored, not put the old value back. Each
//! step has a deadline, so a lock taken twice would fail here, not hang.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use chrono::Utc;
use scribe_core::{events::CoreEvent, host::Flavor, transcript::Transcript};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::appearance::engine::{
        AppearanceEngine, Change as AppearanceChange, CoreAppearance, CustomColor,
    },
    pages::your_data::{
        YourDataController,
        engine::{Change, CoreYourData, YourDataEngine},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// What reached the page, in order: the engine's events and the save's
/// answer.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Event { clips: bool, days: Option<u16> },
    Answer(Result<(), String>),
}

/// `save` on a thread of its own, within a deadline: the answer is logged
/// after it, as the page's thread logs it.
fn answered(engine: &Arc<CoreYourData>, log: &Arc<Mutex<Vec<Heard>>>, change: Change) {
    let (send, receive) = mpsc::channel();
    let engine = engine.clone();
    let log = log.clone();
    std::thread::spawn(move || {
        let answer = engine.set(change).map(|_| ()).map_err(|e| e.message);
        log.lock().unwrap().push(Heard::Answer(answer));
        let _ = send.send(());
    });
    receive
        .recv_timeout(Duration::from_secs(20))
        .expect("the save answered in time");
}

/// The engine's database file under `root` (the first file that starts as
/// a SQLite database does).
fn database(root: &std::path::Path) -> std::path::PathBuf {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if std::fs::read(&path)
                .map(|bytes| bytes.starts_with(b"SQLite format 3\0"))
                .unwrap_or(false)
            {
                return path;
            }
        }
    }
    panic!("no database under {}", root.display());
}

#[test]
fn a_saves_event_reaches_the_page_before_its_answer() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = Arc::new(ShellState::new());
    let host = Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            Flavor::Dev,
            state.clone(),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    let engine = Arc::new(CoreYourData(core.clone()));

    // The page, following the shell's events as the window wires it, and
    // a log of the events next to the answers.
    let page = YourDataController::new(engine.clone());
    let log: Arc<Mutex<Vec<Heard>>> = Arc::default();
    {
        let page = page.downgrade();
        let log = log.clone();
        state.on_event(move |event| {
            if let CoreEvent::SettingsChanged(settings) = event {
                log.lock().unwrap().push(Heard::Event {
                    clips: settings.save_audio_clips,
                    days: settings.history_retention_days,
                });
                if let Some(page) = page.upgrade() {
                    page.on_event(event);
                }
            }
        });
    }
    page.start();
    page.wait_idle();
    let before = engine.settings().unwrap();
    assert_eq!(page.model().settings, before);

    // A save: its event first, then its answer.
    answered(&engine, &log, Change::SaveClips(!before.save_clips));
    assert_eq!(
        log.lock().unwrap().drain(..).collect::<Vec<_>>(),
        [
            Heard::Event {
                clips: !before.save_clips,
                days: before.keep_dictations
            },
            Heard::Answer(Ok(())),
        ]
    );
    let clips = !before.save_clips;

    // Kept for a month and forever by default.
    assert_eq!(
        (before.keep_dictations, before.keep_notes),
        (Some(30), None)
    );
    // A dictation and a note older than a week, and a database that refuses
    // to delete them: a week's window is stored and announced, then
    // applying it fails.
    for (text, note) in [("An old line about kites.", false), ("Note: string.", true)] {
        let mut old = Transcript::new_last_buffer(text, None, None, None).unwrap();
        // Inside the stored windows, past a week's.
        old.created_at = Utc::now() - chrono::Duration::days(20);
        old.is_note = note;
        core.backend()
            .db()
            .unwrap()
            .save_last_transcript_with_history(&old, true)
            .unwrap();
    }
    let conn = rusqlite::Connection::open(database(root)).unwrap();
    let kept: i64 = conn
        .query_row("SELECT count(*) FROM transcripts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 2, "the old dictation and note are stored");
    conn.execute_batch(
        "CREATE TRIGGER refuse_delete BEFORE DELETE ON transcripts \
         BEGIN SELECT RAISE(ABORT, 'refused for the test'); END;",
    )
    .unwrap();
    answered(&engine, &log, Change::KeepDictations(Some(7)));
    let heard: Vec<Heard> = log.lock().unwrap().drain(..).collect();
    assert_eq!(heard.len(), 2, "{heard:?}");
    assert_eq!(
        heard[0],
        Heard::Event {
            clips,
            days: Some(7)
        },
        "stored and announced first"
    );
    assert!(matches!(heard[1], Heard::Answer(Err(_))), "{heard:?}");
    assert_eq!(engine.settings().unwrap().keep_dictations, Some(7));

    // The same through the page, for the notes' window, once the user agreed
    // to what it deletes: it shows what was stored, not the value it had
    // before the refused answer, and says why.
    let (send, receive) = mpsc::channel();
    {
        let page = page.clone();
        std::thread::spawn(move || {
            page.set(Change::KeepNotes(Some(7)));
            page.wait_idle();
            let shorter = page.take_shorter().expect("the page asks first");
            assert_eq!(shorter.past.entries, 1);
            page.set_confirmed(shorter.change, || {});
            page.wait_idle();
            let _ = send.send(());
        });
    }
    receive
        .recv_timeout(Duration::from_secs(20))
        .expect("the page's save answered in time");
    let stored = engine.settings().unwrap();
    assert_eq!(stored.keep_notes, Some(7), "{:?}", page.model());
    assert_eq!(page.model().settings, stored);
    assert!(page.model().error.is_some(), "the refusal is said");

    drop(page);
    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}

/// A custom color saved from the Appearance page keeps the other four as
/// stored when it is saved, not as the page last saw them: another
/// window's accent saved a moment before stays.
#[test]
fn a_custom_color_keeps_the_stored_colors_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    let page = CoreAppearance(core.clone());
    // Another window saves its accent.
    let mut custom = core
        .backend()
        .db()
        .unwrap()
        .get_settings()
        .unwrap()
        .custom_theme;
    custom.accent = "#00ff00".into();
    let mut patch = serde_json::Map::new();
    patch.insert("customTheme".into(), serde_json::to_value(&custom).unwrap());
    scribe_core::settings_store::patch_settings_now(&core, &patch).unwrap();
    // This page saves its background.
    let answer = page
        .change(&AppearanceChange::Custom(
            CustomColor::Background,
            "#101010".into(),
        ))
        .unwrap();
    assert_eq!(answer.custom.background, "#101010");
    assert_eq!(answer.custom.accent, "#00ff00", "the other window's accent");
    assert_eq!(answer, page.settings().unwrap());

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
