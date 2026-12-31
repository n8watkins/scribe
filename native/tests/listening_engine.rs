//! The Listening page's real engine (`CoreListening`) on the real engine
//! started headless in a temporary folder, as `main` starts it: the stored
//! settings, a save of each kind read back, and what it answers before the
//! setup. Nobody can finish the setup while the pages of all-day listening
//! are hidden (`ambient::PAGES_EXIST`), so nothing listens here, and the room
//! test, which would open a microphone, is not started. What the engine does
//! with the settings, the setup and the delete is tested where it is
//! (`crates/scribe-core/src/ambient/tests/settings_page.rs`), and the page on
//! its fixture (`tests/listening.rs`).

use std::sync::Arc;

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::listening::engine::{
        Change, CoreListening, DeleteFromTimelineToo, ListeningEngine, ListeningSettings, Now,
        Setup, Speech,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

#[test]
fn the_page_runs_on_the_real_engine() {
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
    let page = CoreListening(core.clone());

    // As they start out: everything on but listening itself.
    let first = page.settings().unwrap();
    assert_eq!(first, ListeningSettings::default());
    assert!(!first.set_up);
    assert!(first.starts_with_scribe && first.asks_when_away);
    assert!(first.shows_mark && first.open_sound && first.saves_audio);
    assert_eq!((first.mic_id, first.keep_days), (None, None));
    assert_eq!(first.history_deletes, DeleteFromTimelineToo::Ask);
    // Its key is given only in a Scribe that shows these pages
    // (`hotkeys::give_new_keys`).
    assert_eq!(first.key, "");
    assert_eq!(page.speech(), Speech::NoModel, "a new folder has none");
    assert_eq!(page.now(), Now::default());

    // Each setting is saved, answered as stored, and read back.
    let mut expected = ListeningSettings::default();
    for change in [
        Change::StartsWithScribe(false),
        Change::Mic(Some("a microphone that is not here".into())),
        Change::Mic(None),
        Change::AsksWhenAway(false),
        Change::ShowsMark(false),
        Change::OpenSound(false),
        Change::SavesAudio(false),
        Change::KeepDays(Some(30)),
        Change::KeepDays(None),
        Change::HistoryDeletes(DeleteFromTimelineToo::Always),
        Change::HistoryDeletes(DeleteFromTimelineToo::Never),
    ] {
        expected.apply(&change);
        assert_eq!(page.save(&change).unwrap(), expected, "{change:?}");
        assert_eq!(page.settings().unwrap(), expected, "{change:?}");
    }

    // Without everyone's word, and in a Scribe whose pages are hidden, the
    // setup is refused and nothing is stored; the switch has nothing to turn.
    let setup = |everyone_agrees| Setup {
        everyone_agrees,
        saves_audio: true,
        keep_days: Some(30),
    };
    let refused = page.finish_setup(setup(false)).unwrap_err();
    assert_eq!(refused.code, "listening_not_agreed");
    let refused = page.finish_setup(setup(true)).unwrap_err();
    assert_eq!(refused.code, "listening_not_ready");
    assert_eq!(page.turn(true).unwrap_err().code, "listening_not_open");
    assert_eq!(page.settings().unwrap(), expected);
    assert_eq!(page.now(), Now::default());

    // Nothing to delete is no error.
    page.delete_everything().unwrap();
    assert_eq!(page.settings().unwrap(), expected);

    drop(page);
    let shutdown = EngineShutdown::new(move || engine::stop(&core));
    let _ = shutdown.run("test");
}
