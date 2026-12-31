//! A delete confirmed on the History page happens, whatever else the page
//! is doing and even when the window closes or Scribe quits at once: the
//! page in the main window on Slint's headless platform, on the fixture
//! engine with its analysis (and its deletes) held.
//!
//! Each case starts an analysis that does not end, confirms the dialog,
//! closes the window as Alt+F4 and the taskbar do, and only then looks:
//! the entries are gone while the analysis still runs, a dictation made
//! after the confirm stays, and the analysis lands on its own note.
//!
//! One test, so the testing backend is set up once.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{
    error::CommandError,
    settings::DeleteFromTimelineToo,
    transcript::{Transcript, TranscriptSearchResult},
};
use scribe_native::{
    nav::Page,
    pages::history::{
        engine::{
            EveryTime, HistoryEngine, HistorySettings, Place, SearchQuery, Space, TimelineCopies,
            WrittenBy,
        },
        fixtures::{FixtureHistory, FixturePlayer},
    },
    shutdown::{EngineShutdown, Outcome, QUIT_WAIT, quit_wait},
    state::ShellState,
    ui::{HistoryData, ScribeWindow},
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};

/// A gate a call waits at while it is shut.
#[derive(Default)]
struct Gate {
    shut: Mutex<bool>,
    moved: Condvar,
}

impl Gate {
    fn shut(&self, shut: bool) {
        *self.shut.lock().unwrap() = shut;
        self.moved.notify_all();
    }

    fn pass(&self) {
        let shut = self.shut.lock().unwrap();
        drop(self.moved.wait_while(shut, |shut| *shut).unwrap());
    }
}

/// The fixture engine with a slow local LLM and a slow disk.
struct Slow {
    fixture: FixtureHistory,
    analysis: Gate,
    deletes: Gate,
    analyzing: Mutex<Vec<String>>,
}

impl Slow {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            fixture: FixtureHistory::new(12, None),
            analysis: Gate::default(),
            deletes: Gate::default(),
            analyzing: Mutex::default(),
        })
    }

    fn notes(&self) -> usize {
        let all = self.fixture.transcripts();
        all.iter().filter(|t| t.is_note).count()
    }

    fn dictations(&self) -> usize {
        self.fixture.count() - self.notes()
    }

    fn has(&self, id: &str) -> bool {
        self.fixture.transcripts().iter().any(|t| t.id == id)
    }
}

impl HistoryEngine for Slow {
    fn settings(&self) -> Result<HistorySettings, CommandError> {
        self.fixture.settings()
    }
    fn search(&self, query: &SearchQuery) -> Result<TranscriptSearchResult, CommandError> {
        self.fixture.search(query)
    }
    fn copy(&self, id: &str) -> Result<(), CommandError> {
        self.fixture.copy(id)
    }
    fn copy_audio(&self, id: &str) -> Result<(), CommandError> {
        self.fixture.copy_audio(id)
    }
    fn paste(&self, id: &str) -> Result<Option<String>, CommandError> {
        self.fixture.paste(id)
    }
    fn open_externally(&self, id: &str) -> Result<(), CommandError> {
        self.fixture.open_externally(id)
    }
    fn delete(&self, ids: &[String]) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.delete(ids)
    }
    fn delete_audio(&self, ids: &[String]) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.delete_audio(ids)
    }
    fn timeline_copies(&self, ids: &[String]) -> Result<TimelineCopies, CommandError> {
        self.fixture.timeline_copies(ids)
    }
    fn delete_on_timeline(&self, ids: &[String]) -> Result<(), CommandError> {
        self.fixture.delete_on_timeline(ids)
    }
    fn clear_history_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.clear_history_audio(confirmed)
    }
    fn clear_notes_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.clear_notes_audio(confirmed)
    }
    fn space(&self) -> Result<Space, CommandError> {
        self.fixture.space()
    }
    fn recording_sizes(&self, ids: &[String]) -> Result<Vec<Option<u64>>, CommandError> {
        self.fixture.recording_sizes(ids)
    }
    fn show_file(&self, id: &str) -> Result<(), CommandError> {
        self.fixture.show_file(id)
    }
    fn open_audio_folder(&self) -> Result<(), CommandError> {
        self.fixture.open_audio_folder()
    }
    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.clear_history(confirmed)
    }
    fn clear_notes(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.clear_notes(confirmed)
    }
    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError> {
        self.fixture.clip(id)
    }
    fn combine(&self, ids: &[String]) -> Result<String, CommandError> {
        self.fixture.combine(ids)
    }
    fn save_combined(&self, text: &str) -> Result<(), CommandError> {
        self.fixture.save_combined(text)
    }
    fn set_kind(&self, id: &str, note: bool) -> Result<(), CommandError> {
        self.deletes.pass();
        self.fixture.set_kind(id, note)
    }
    fn analyze(&self, id: &str) -> Result<Transcript, CommandError> {
        self.analyzing.lock().unwrap().push(id.to_string());
        self.analysis.pass();
        let answer = self.fixture.analyze(id);
        self.analyzing.lock().unwrap().retain(|a| a != id);
        answer
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.fixture.copy_text(text)
    }
    fn fix(&self, id: &str, place: &Place, written: &str) -> Result<Transcript, CommandError> {
        self.fixture.fix(id, place, written)
    }
    fn preview(&self, heard: &str, written: &str) -> Result<EveryTime, CommandError> {
        self.fixture.preview(heard, written)
    }
    fn every_time(&self, id: &str, heard: &str, written: &str) -> Result<(), CommandError> {
        self.fixture.every_time(id, heard, written)
    }
    fn written_by(&self, id: &str, at: usize) -> Result<Vec<WrittenBy>, CommandError> {
        self.fixture.written_by(id, at)
    }
    fn put_back(&self, id: &str, word: &WrittenBy) -> Result<(Transcript, bool), CommandError> {
        self.fixture.put_back(id, word)
    }
    fn turn_on(&self, suggestion_id: &str) -> Result<(), CommandError> {
        self.fixture.turn_on(suggestion_id)
    }
}

/// Runs what the page's threads queued for the interface thread, as the
/// event loop would, without waiting for them.
fn spin() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    slint::platform::update_timers_and_animations();
}

/// Spins until `done` holds, for 5 seconds at most; whether it did.
fn soon(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        spin();
    }
    true
}

fn button(ui: &ScribeWindow, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
}

/// Presses "Clear all" once the page offers it.
fn press_clear_all(ui: &ScribeWindow) {
    let offered = || {
        let clear = button(ui, "Clear all");
        clear.is_some_and(|b| b.accessible_enabled() != Some(false))
    };
    assert!(soon(offered), "Clear all is offered");
    button(ui, "Clear all")
        .unwrap()
        .invoke_accessible_default_action();
}

/// Opens History on a fresh engine, on Notes when `notes`.
fn open(main: &MainWindow, notes: bool) -> (Arc<Slow>, ScribeWindow) {
    let slow = Slow::new();
    main.use_history(slow.clone(), Arc::new(FixturePlayer::new(None, true)));
    main.open(Some(Page::History)).unwrap();
    assert!(soon(|| main.history().is_some_and(|p| p.model().total > 0)));
    let ui = main.window().unwrap();
    if notes {
        ui.global::<HistoryData>().invoke_tab_changed(1);
        let shown = || {
            let m = main.history().unwrap().model();
            m.notes_only() && m.total > 0
        };
        assert!(soon(shown));
    }
    spin();
    (slow, ui)
}

/// Analyze pressed on the first note, with an LLM that does not answer: the
/// note's id, once the engine is asked.
fn start_analysis(slow: &Slow, ui: &ScribeWindow) -> String {
    slow.analysis.shut(true);
    let note = slow.fixture.transcripts().into_iter().find(|t| t.is_note);
    let note = note.unwrap().id;
    ui.global::<HistoryData>()
        .invoke_analyze(note.as_str().into());
    assert!(soon(|| !slow.analyzing.lock().unwrap().is_empty()));
    note
}

/// The dialog opens on Cancel: Tab, then Enter on its confirm button.
fn confirm(ui: &ScribeWindow, title: &str) {
    assert!(soon(|| ui.get_dialog_open()), "the dialog for {title}");
    assert_eq!(ui.get_dialog().title, title);
    confirm_with_keys(ui);
}

/// The page's own question, where there is audio: "Text and audio", then its
/// red button the same way.
fn confirm_all_of_it(ui: &ScribeWindow, title: &str) {
    let data = ui.global::<HistoryData>();
    assert!(soon(|| data.get_removal_open()), "the question {title}");
    assert_eq!(data.get_removal_title(), title);
    assert!(!data.get_removal_with_text(), "audio only is chosen first");
    data.invoke_choose_removal(true);
    assert!(soon(|| data.get_removal_with_text()));
    confirm_with_keys(ui);
}

fn confirm_with_keys(ui: &ScribeWindow) {
    assert!(button(ui, "Cancel").is_some());
    for key in [Key::Tab, Key::Return] {
        let key: slint::SharedString = key.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
        slint::platform::update_timers_and_animations();
    }
}

/// A delete confirmed, the window closed on it, and History open again
/// before it is done: the entry is still listed. The window now.
fn reopen_during_a_delete(main: &MainWindow, slow: &Slow, ui: &ScribeWindow) -> ScribeWindow {
    slow.deletes.shut(true);
    ui.global::<HistoryData>().invoke_delete("fx00001".into());
    confirm_all_of_it(ui, "Delete this dictation?");
    close(main, ui);
    main.open(Some(Page::History)).unwrap();
    assert!(soon(|| main
        .history()
        .is_some_and(|p| p.model().transcript("fx00001").is_some())));
    main.window().unwrap()
}

/// Alt+F4, or Close window on the taskbar.
fn close(main: &MainWindow, ui: &ScribeWindow) {
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(soon(|| !main.is_open()), "the window closed");
    assert!(main.history().is_none(), "the page went with it");
}

/// What `slow` holds once the page has closed with the analysis of `note`
/// still running: `gone` comes true meanwhile, a dictation and a note made
/// now stay for good, and the analysis changes its own note at most.
fn settles(what: &str, slow: &Arc<Slow>, note: &str, gone: impl Fn(&Slow) -> bool) {
    assert!(soon(|| gone(slow)), "{what}: what was confirmed is gone");
    assert_eq!(slow.analyzing.lock().unwrap().len(), 1, "{what}");
    let mut new = Vec::new();
    for is_note in [false, true] {
        let mut made = Transcript::new_last_buffer("Said later.", None, None, None).unwrap();
        made.is_note = is_note;
        new.push(made.id.clone());
        slow.fixture.add(made);
    }
    let before = slow.fixture.count();
    let kept = slow.has(note);
    slow.analysis.shut(false);
    assert!(soon(|| slow.analyzing.lock().unwrap().is_empty()));
    spin();
    assert_eq!(slow.fixture.count(), before, "{what}: nothing came or went");
    assert!(new.iter().all(|id| slow.has(id)), "{what}");
    assert_eq!(slow.has(note), kept, "{what}: no deleted note came back");
    let fresh = "A fresh invented summary.";
    for t in slow.fixture.transcripts() {
        let analyzed = t.analysis.as_deref() == Some(fresh);
        assert_eq!(analyzed, t.id == note, "{what}: {}", t.id);
    }
}

#[test]
fn a_confirmed_delete_happens_when_the_window_closes_at_once() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let mut lost = Vec::new();
    // Every case runs, so a failure names all that are lost.
    let mut case = |name: &str, run: &dyn Fn(&str)| {
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(name)));
        if ran.is_err() {
            lost.push(name.to_string());
        }
        // The next case opens a window and a page of its own.
        if let Some(ui) = main.window() {
            close(&main, &ui);
        }
    };

    case("Clear all", &|name| {
        let (slow, ui) = open(&main, false);
        let note = start_analysis(&slow, &ui);
        press_clear_all(&ui);
        confirm_all_of_it(&ui, "Clear all dictations?");
        close(&main, &ui);
        settles(name, &slow, &note, |s| s.dictations() == 0);
        assert!(slow.has(&note), "notes are kept");
    });

    // The first choice, "Audio only".
    case("Clear the audio", &|name| {
        let (slow, ui) = open(&main, false);
        let note = start_analysis(&slow, &ui);
        let dictations = slow.dictations();
        press_clear_all(&ui);
        let data = ui.global::<HistoryData>();
        assert!(soon(|| data.get_removal_open()));
        confirm_with_keys(&ui);
        close(&main, &ui);
        settles(name, &slow, &note, |s| {
            let all = s.fixture.transcripts();
            all.iter().all(|t| t.is_note || t.audio_path.is_none())
        });
        assert_eq!(slow.dictations(), dictations + 1, "every text is kept");
        let all = slow.fixture.transcripts();
        assert!(all.iter().any(|t| t.audio_path.is_some()), "the notes' too");
    });

    case("Clear notes", &|name| {
        let (slow, ui) = open(&main, true);
        let note = start_analysis(&slow, &ui);
        ui.global::<HistoryData>().invoke_clear_all();
        confirm_all_of_it(&ui, "Clear all notes?");
        close(&main, &ui);
        settles(name, &slow, &note, |s| s.notes() == 0);
        assert!(slow.dictations() > 1, "dictations are kept");
    });

    case("delete one", &|name| {
        let (slow, ui) = open(&main, true);
        let note = start_analysis(&slow, &ui);
        let says_so = || button(&ui, "Analyzing...").is_some();
        assert!(soon(says_so), "the row says so");
        let other = other_note(&slow, &note);
        ui.global::<HistoryData>()
            .invoke_delete(other.as_str().into());
        confirm(&ui, "Delete this note?");
        close(&main, &ui);
        settles(name, &slow, &note, |s| !s.has(&other));
    });

    case("delete a selected one", &|name| {
        let (slow, ui) = open(&main, true);
        let note = start_analysis(&slow, &ui);
        let other = other_note(&slow, &note);
        let data = ui.global::<HistoryData>();
        data.invoke_toggle_select(note.as_str().into());
        data.invoke_toggle_select(other.as_str().into());
        spin();
        data.invoke_delete(other.as_str().into());
        confirm(&ui, "Delete this note?");
        close(&main, &ui);
        settles(name, &slow, &note, |s| !s.has(&other));
        assert!(slow.has(&note), "the other selected note is kept");
    });

    // The tray's Quit right after the confirm: the engine stops only once
    // the entries are gone.
    case("Quit", &|_| {
        let (slow, ui) = open(&main, false);
        start_analysis(&slow, &ui);
        slow.deletes.shut(true);
        press_clear_all(&ui);
        confirm_all_of_it(&ui, "Clear all dictations?");
        let releaser = {
            let slow = slow.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                slow.deletes.shut(false);
            })
        };
        let left = Arc::new(Mutex::new(None));
        let shutdown = EngineShutdown::new({
            let (slow, left) = (slow.clone(), left.clone());
            move || *left.lock().unwrap() = Some(slow.dictations())
        });
        let asked = Instant::now();
        let work = main.close_for_quit();
        assert_eq!(
            shutdown.run_after(&[work.as_ref()], quit_wait(false), "test quit"),
            Outcome::Finished
        );
        assert!(asked.elapsed() < QUIT_WAIT, "it did not wait for the LLM");
        releaser.join().unwrap();
        slow.analysis.shut(false);
        assert_eq!(*left.lock().unwrap(), Some(0), "cleared before the stop");
    });

    // A delete that fails with the page closed: History says so when it
    // opens next, once.
    case("a failure after the close", &|_| {
        let (slow, ui) = open(&main, false);
        slow.deletes.shut(true);
        ui.global::<HistoryData>().invoke_delete("fx00001".into());
        confirm_all_of_it(&ui, "Delete this dictation?");
        close(&main, &ui);
        slow.fixture.fail_next("The database is busy.");
        slow.deletes.shut(false);
        let tried = || slow.fixture.calls().contains(&"delete fx00001".to_string());
        assert!(soon(tried));
        show(&main);
        assert!(soon(|| error_shown(&main).as_deref() == Some(REFUSED)));
        assert!(slow.has("fx00001"));
        close(&main, &main.window().unwrap());
        show(&main);
        assert_eq!(main.history().unwrap().model().error, None);
        close(&main, &main.window().unwrap());
    });

    // The entry went and the Timeline's copy did not: told the same way.
    case("the Timeline fails after the close", &|_| {
        let (slow, ui) = open(&main, false);
        let copies = [("fx00001", true)];
        slow.fixture.listen(DeleteFromTimelineToo::Always, &copies);
        close(&main, &ui);
        show(&main);
        let ui = main.window().unwrap();
        slow.deletes.shut(true);
        ui.global::<HistoryData>().invoke_delete("fx00001".into());
        confirm_all_of_it(&ui, "Delete this dictation?");
        close(&main, &ui);
        slow.fixture.fail_timeline(true);
        slow.deletes.shut(false);
        let call = "delete-on-timeline fx00001".to_string();
        assert!(soon(|| slow.fixture.calls().contains(&call)));
        show(&main);
        assert!(soon(|| error_shown(&main).as_deref() == Some(COPY_KEPT)));
        assert!(!slow.has("fx00001"), "it is gone from History");
        close(&main, &main.window().unwrap());
    });

    // History opened again before the delete is done: that page is told.
    case("reopened, and the entry goes", &|_| {
        let (slow, ui) = open(&main, false);
        reopen_during_a_delete(&main, &slow, &ui);
        slow.deletes.shut(false);
        let page = main.history().unwrap();
        let gone = || page.model().transcript("fx00001").is_none();
        assert!(soon(gone), "the deleted entry leaves the list");
        assert_eq!(page.model().error, None);
    });

    case("reopened, and the delete fails", &|_| {
        let (slow, ui) = open(&main, false);
        reopen_during_a_delete(&main, &slow, &ui);
        slow.fixture.fail_next("The database is busy.");
        slow.deletes.shut(false);
        assert!(soon(|| error_shown(&main).is_some()), "the failure shows");
        assert_eq!(error_shown(&main).as_deref(), Some(REFUSED));
        assert!(slow.has("fx00001"));
    });

    // A late answer closes its own dialog only.
    case("reopened, with another dialog open", &|_| {
        let (slow, ui) = open(&main, false);
        let ui = reopen_during_a_delete(&main, &slow, &ui);
        ui.global::<HistoryData>().invoke_delete("fx00002".into());
        assert!(soon(|| ui.get_dialog_open()));
        slow.deletes.shut(false);
        assert!(soon(|| !slow.has("fx00001")));
        let end = Instant::now() + Duration::from_millis(500);
        while Instant::now() < end {
            spin();
            assert!(ui.get_dialog_open(), "the other dialog stays");
        }
        confirm(&ui, "Delete this note?");
        assert!(soon(|| !ui.get_dialog_open()), "its own answer closes it");
        assert!(!slow.has("fx00002"));
    });

    // With the page open: a delete runs beside an analysis, whose row goes
    // on saying so, also after a look at the other tab.
    case("beside an analysis", &|_| {
        let (slow, ui) = open(&main, true);
        let note = start_analysis(&slow, &ui);
        let other = other_note(&slow, &note);
        let data = ui.global::<HistoryData>();
        data.invoke_delete(other.as_str().into());
        confirm(&ui, "Delete this note?");
        assert!(soon(|| !ui.get_dialog_open()), "the dialog closed");
        assert!(!slow.has(&other));
        let page = main.history().unwrap();
        assert!(page.model().transcript(&other).is_none(), "off the list");
        assert!(soon(|| button(&ui, "Analyzing...").is_some()));
        data.invoke_tab_changed(0);
        assert!(soon(|| button(&ui, "Analyzing...").is_none()));
        data.invoke_tab_changed(1);
        assert!(soon(|| button(&ui, "Analyzing...").is_some()));
        slow.analysis.shut(false);
        assert!(soon(|| button(&ui, "Analyzing...").is_none()));
        let model = page.model();
        let fresh = model.transcript(&note).unwrap().analysis.clone();
        assert_eq!(fresh.as_deref(), Some("A fresh invented summary."));
        assert_eq!(model.error, None);

        // An analysis that fails says why, as before.
        slow.analysis.shut(true);
        data.invoke_analyze(note.as_str().into());
        assert!(soon(|| !slow.analyzing.lock().unwrap().is_empty()));
        slow.fixture.fail_next("The model is not loaded.");
        slow.analysis.shut(false);
        assert!(soon(|| page.model().analyzing.is_empty()));
        let error = page.model().error;
        assert_eq!(error.as_deref(), Some("The model is not loaded."));

        // One whose note the user cleared meanwhile has nothing to say.
        slow.analysis.shut(true);
        data.invoke_analyze(note.as_str().into());
        assert!(soon(|| !slow.analyzing.lock().unwrap().is_empty()));
        data.invoke_clear_all();
        confirm_all_of_it(&ui, "Clear all notes?");
        assert!(soon(|| !data.get_removal_open()));
        assert_eq!(slow.notes(), 0);
        slow.analysis.shut(false);
        page.wait_idle();
        assert_eq!((page.model().error, slow.notes()), (None, 0));
        drop(page);
        close(&main, &ui);
    });

    assert!(lost.is_empty(), "lost: {lost:?}");
}

/// What History says when the disk refuses to delete one entry.
const REFUSED: &str = "The entry could not be deleted. The database is busy.";

/// And when the Timeline refuses, once the entry is gone.
const COPY_KEPT: &str = "It is gone from History, but its copy on the Timeline could not be deleted. You can delete it there.";

fn error_shown(main: &MainWindow) -> Option<String> {
    main.history()?.model().error
}

/// Opens History, on the engine set last, and waits for its first page.
fn show(main: &MainWindow) {
    main.open(Some(Page::History)).unwrap();
    assert!(soon(|| main.history().is_some()));
    main.history().unwrap().wait_idle();
    spin();
}

fn other_note(slow: &Slow, note: &str) -> String {
    let all = slow.fixture.transcripts();
    let other = all.into_iter().find(|t| t.is_note && t.id != note);
    other.unwrap().id
}
