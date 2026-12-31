//! The Timeline's real engine (`CoreTimeline`) on the real engine started
//! headless in a temporary folder, as `main` starts it. Nobody has set up
//! all-day listening there and nobody can yet, so no microphone is opened:
//! the page finds a Timeline without a day, every action says that it isn't
//! set up, and a copy in History can still be deleted. What the calls do to
//! a Timeline is tested where it is (`crates/scribe-ambient`), and the page
//! on its fixture (`src/pages/timeline/tests.rs`).

use std::sync::Arc;
use std::time::Duration;

use scribe_core::{host::Flavor, transcript::Transcript};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::timeline::engine::{
        ConversationId, CoreTimeline, DeletionId, Item, PhraseId, Stay, TimelineEngine, wav,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

#[test]
fn before_the_setup_the_page_reads_an_empty_timeline() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(ShellState::new());
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            state.clone(),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    let page = CoreTimeline(core.clone());

    let now = page.now();
    assert_eq!(now.status, None, "not set up");
    assert_eq!(now.question, None);
    assert!(
        now.asks_when_away,
        "the setting is on until it's turned off"
    );
    let day = page.read_day(page.time().date_naive()).unwrap();
    assert!(day.timeline.phrases.is_empty() && day.open.is_none());
    assert!(page.search("anything", 10).unwrap().is_empty());

    let phrase = Item::Phrase(PhraseId(1));
    let refused = [
        page.pause().unwrap_err(),
        page.pause_for(Duration::from_secs(60)).unwrap_err(),
        page.resume().unwrap_err(),
        page.guest().unwrap_err(),
        page.stay(Stay::OneHour).unwrap_err(),
        page.delete(&[phrase]).unwrap_err(),
        page.delete_last(Duration::from_secs(600)).unwrap_err(),
        page.undo(DeletionId(1)).unwrap_err(),
        page.edit(phrase, "words").unwrap_err(),
        page.note_text(&[phrase]).unwrap_err(),
        page.conversation_items(ConversationId(1)).unwrap_err(),
        page.phrase_clip(PhraseId(1)).unwrap_err(),
    ];
    for error in refused {
        assert_eq!(error.code, "timeline_off");
    }

    // "Also delete the dictation from History".
    let dictation = Transcript::new_last_buffer("invented words", None, None, None).unwrap();
    {
        let db = core.backend().db().unwrap();
        db.save_note_transcript(&dictation).unwrap();
        assert!(db.get_transcript_by_id(&dictation.id).unwrap().is_some());
    }
    page.delete_in_history(std::slice::from_ref(&dictation.id))
        .unwrap();
    {
        let db = core.backend().db().unwrap();
        assert!(db.get_transcript_by_id(&dictation.id).unwrap().is_none());
    }

    drop(page);
    let shutdown = EngineShutdown::new(move || engine::stop(&core));
    let _ = shutdown.run("test");
}

/// What the page plays is a WAV file the player reads, as loud as it was.
#[test]
fn a_sound_becomes_a_file_the_player_reads() {
    use scribe_core::ambient::pages::audio::Sound;
    use scribe_native::pages::history::player::Clip;

    let sound = Sound {
        rate: 16_000,
        samples: vec![0.0, 0.5, -0.5, 2.0],
        start: None,
        finished: true,
    };
    let clip = Clip::decode(&wav(&sound).unwrap()).unwrap();
    assert_eq!((clip.rate, clip.channels), (16_000, 1));
    for (played, meant) in clip.samples.iter().zip([0.0, 0.5, -0.5, 1.0]) {
        assert!((played - meant).abs() < 0.001, "{played} for {meant}");
    }
    assert_eq!(clip.samples.len(), 4);
}
