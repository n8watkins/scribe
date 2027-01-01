//! The Stage 1c proof screen (`ui/proofs.slint`, `--proof-screen`): a
//! History-like list, a search field and an editor on fixture rows, so the
//! Windows proofs (`scripts/proofs.ps1`) can drive a real window of the real
//! shell with real keys. Not a page of the app: the History page is Stage 4.
//!
//! Unlike the status window, closing this one destroys it and leaves the
//! shell running, as the main window will once there is a tray (Stage 3), so
//! the proofs can measure what a closed window gives back. A second launch
//! (`scribe-native --data-dir <folder> show`) opens it again.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use scribe_core::{error::CommandError, host::no_main_window};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::host::WindowPort;
use crate::ui::{ProofRow, ProofWindow};

type Size = Arc<Mutex<Option<(u32, u32)>>>;

/// The file a proof run writes a DPI into (`144` for 150%) to have the open
/// window told its monitor's scale changed, as a move to another monitor
/// tells it. Read and deleted by the open window, in the data folder.
pub const DPI_REQUEST_FILE: &str = "proof-dpi.txt";

/// The number of the next made-up question.
#[cfg(feature = "e2e-audio")]
static NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// What a click led to, made up as well, as no engine is there to say it:
/// `--show-listening=not-answered` for an answer to the last question that
/// could not be taken, and `not-stopped` for "Stop" that could not close both
/// sides of the call. Whether it was one of them.
#[cfg(feature = "e2e-audio")]
pub fn made_up_outcome(args: &[String]) -> bool {
    use crate::{mark_window, question_window};
    use std::sync::atomic::Ordering;
    let is = |word: &str| args.iter().any(|arg| arg == word);
    if is("--show-listening=not-answered") {
        let last = NUMBER.load(Ordering::Relaxed) - 1;
        on_the_windows_thread(move || {
            question_window::answered(last, scribe_core::ambient::Answered::Failed);
        });
    } else if is("--show-listening=not-stopped") {
        on_the_windows_thread(|| mark_window::stopped(crate::made_up::CALL, "Discord", false));
    } else {
        return false;
    }
    true
}

/// A second launch is heard on a thread of its own, and the mark and the card
/// live on the windows' one.
#[cfg(feature = "e2e-audio")]
fn on_the_windows_thread(run: impl FnOnce() + Send + 'static) {
    if let Err(error) = slint::invoke_from_event_loop(run) {
        log::error!("The made-up outcome could not be told: {error}");
    }
}

/// The states `scripts/dictation.ps1` has all-day listening show, by the word
/// a second launch brings (`--show-listening=paused`), in the test-only build
/// alone (`e2e-audio`): on CI nothing listens all day. Any other word is not
/// set up. `ask-guest`, `ask-call` and `ask-still-here` are Scribe's questions,
/// each time a new one, in the words the Timeline has for them. `touched` is
/// listening after a touch of the PC answered the last one. `recording` and
/// the other names that begin with it are a call that has been recorded for
/// twelve minutes ([`crate::made_up::listening`]), and so are `ask-call-records`,
/// `ask-call-browser` and `ask-call-alone` for the question before it.
/// [`made_up_outcome`] has what comes of a click on those.
#[cfg(feature = "e2e-audio")]
pub fn made_up_listening(args: &[String]) -> Option<crate::on_screen::Told> {
    use scribe_core::ambient::shown::{Main, Mark, Shown};
    use std::sync::atomic::Ordering;
    let word = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--show-listening="))?;
    let asks = word.strip_prefix("ask-");
    if asks.is_some() || word.starts_with("recording") {
        let mut told = crate::made_up::listening(asks.unwrap_or(word))?.told;
        let listening = told.listening.as_mut();
        let asked = listening.and_then(|now| Some(&mut now.question.as_mut()?.number));
        let call = told.calls.question.as_mut().map(|asked| &mut asked.number);
        if let Some(number) = asked.or(call) {
            *number = NUMBER.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(recording) = &mut told.calls.recording {
            // The clock on the mark is the PC's.
            let twelve_minutes = chrono::TimeDelta::seconds(12 * 60 + 4);
            recording.since_ms = (chrono::Utc::now() - twelve_minutes).timestamp_millis();
        }
        return Some(told);
    }
    let (mark, text, main) = match word {
        "listening" | "touched" => (Mark::Listening, "Listening since 9:00 AM", Main::Pause),
        "paused" => (
            Mark::Paused,
            "Paused: Discord is using the microphone",
            Main::Resume,
        ),
        "away" => (Mark::Away, "Away: PC locked since 9:00 AM", Main::Pause),
        "answer" => (
            Mark::Answer,
            "Needs your answer: Discord is using the microphone",
            Main::Answer,
        ),
        "problem" => (
            Mark::Problem,
            "Not listening: no microphone works",
            Main::Pause,
        ),
        _ => return Some(crate::on_screen::Told::default()),
    };
    let listening = Some(Shown {
        mark,
        text: text.into(),
        main,
        hears: mark == Mark::Listening,
        asks_when_away: true,
        question: None,
        just_over: (word == "touched").then(|| NUMBER.load(Ordering::Relaxed) - 1),
    });
    Some(crate::on_screen::Told {
        listening,
        ..Default::default()
    })
}

const TEXTS: [&str; 12] = [
    "Can you take a look at the pull request when you get a chance? I think the retry logic in the sync worker is finally right.",
    "Remember to book the dentist for early December, and add a calendar reminder a week before.",
    "Thanks for the quick turnaround on the landing page copy. The new hero line reads much better.",
    "Idea for Scribe: a settings search box at the top of the Settings view, so you can jump straight to the right card.",
    "The meeting moved to Thursday at two. Please bring the latency numbers from the benchmark.",
    "The bug only happens when the microphone is unplugged during a hands free recording.",
    "Grocery list: oat milk, coffee beans, spinach, two lemons, and the good sourdough.",
    "Draft reply to the client: we can deliver the first milestone by the fifteenth.",
    "Write the release notes in plain language. Lead with the security fixes.",
    "Function names should be verbs. Rename user data loader to load user data.",
    "Testing one two three. This is a quick microphone check after switching headsets.",
    "Call the bank about the card, and pick up the package before Saturday.",
];

/// The fixture: 24 rows, every third one a note.
pub fn fixture_rows() -> Vec<ProofRow> {
    (0..24)
        .map(|i| ProofRow {
            title: format!("Dictation {}", i + 1).into(),
            when: format!("{} min ago", (i + 1) * 7).into(),
            text: TEXTS[i % TEXTS.len()].into(),
            note: i % 3 == 1,
        })
        .collect()
}

/// The rows whose text or title holds `query` (any case), notes only when
/// asked.
pub fn filter(rows: &[ProofRow], query: &str, notes_only: bool) -> Vec<ProofRow> {
    let query = query.trim().to_lowercase();
    rows.iter()
        .filter(|row| !notes_only || row.note)
        .filter(|row| {
            query.is_empty()
                || row.text.to_lowercase().contains(&query)
                || row.title.to_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

/// Gives a proof window its rows and what its search and its rows do.
pub fn wire(ui: &ProofWindow) {
    let all = Rc::new(fixture_rows());
    ui.set_rows(ModelRc::new(VecModel::from(all.as_ref().clone())));
    let window = ui.as_weak();
    ui.on_search(move |query, notes_only| {
        if let Some(ui) = window.upgrade() {
            ui.set_current(0);
            ui.set_opened_row(-1);
            ui.set_rows(ModelRc::new(VecModel::from(filter(
                &all, &query, notes_only,
            ))));
        }
    });
    let window = ui.as_weak();
    ui.on_open_row(move |index| {
        let Some(ui) = window.upgrade() else { return };
        let rows = ui.get_rows();
        let Some(row) = usize::try_from(index).ok().and_then(|i| rows.row_data(i)) else {
            return;
        };
        ui.set_editor_text(row.text.clone());
        ui.set_opened_row(index);
        ui.set_opened(
            format!(
                "Opened {} of {}: {}",
                index + 1,
                rows.row_count(),
                row.title
            )
            .into(),
        );
    });
}

/// The proof screen on the UI thread: the window while it is open, and
/// nothing of it while it is closed.
pub struct ProofScreen {
    inner: Rc<Inner>,
}

struct Inner {
    window: RefCell<Option<ProofWindow>>,
    size: Size,
    /// Keeps the scale shown and looks for a DPI request while open.
    watch: slint::Timer,
    dpi_request: PathBuf,
}

thread_local! {
    /// The screen, for calls that arrive from other threads through the
    /// event loop ([`ProofPort`]).
    static SCREEN: RefCell<Option<Rc<Inner>>> = const { RefCell::new(None) };
}

impl ProofScreen {
    /// `data_root` is this copy's data folder, where a DPI request is looked
    /// for ([`DPI_REQUEST_FILE`]).
    pub fn new(data_root: &std::path::Path) -> Self {
        let inner = Rc::new(Inner {
            window: RefCell::new(None),
            size: Arc::default(),
            watch: slint::Timer::default(),
            dpi_request: data_root.join(DPI_REQUEST_FILE),
        });
        SCREEN.with(|screen| *screen.borrow_mut() = Some(inner.clone()));
        Self { inner }
    }

    /// The screen as the host reaches it from any thread.
    pub fn port(&self) -> ProofPort {
        ProofPort {
            size: self.inner.size.clone(),
        }
    }

    /// Opens the window in front (it was asked for by name on the command
    /// line), or brings the open one forward.
    pub fn open(&self) -> Result<(), slint::PlatformError> {
        self.inner.open()
    }

    pub fn is_open(&self) -> bool {
        self.inner.window.borrow().is_some()
    }

    /// The shell is quitting: the window goes now, so nothing stays on
    /// screen while the engine stops.
    pub fn close_for_quit(&self) {
        self.inner.drop_window();
    }
}

impl Inner {
    fn open(self: &Rc<Self>) -> Result<(), slint::PlatformError> {
        if let Some(ui) = self.window.borrow().as_ref() {
            reveal(ui);
            return Ok(());
        }
        let ui = ProofWindow::new()?;
        wire(&ui);
        let size = self.size.clone();
        ui.on_resized(move |width, height| {
            *size.lock().unwrap_or_else(PoisonError::into_inner) = logical(width, height);
        });
        let screen = Rc::downgrade(self);
        ui.window().on_close_requested(move || {
            // The window is destroyed, not kept hidden: the component is
            // dropped once this callback has returned.
            if let Some(screen) = screen.upgrade() {
                slint::Timer::single_shot(Duration::ZERO, move || screen.drop_window());
            }
            slint::CloseRequestResponse::HideWindow
        });
        ui.show()?;
        reveal(&ui);
        let shown = ui.window().size().to_logical(ui.window().scale_factor());
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) =
            logical(shown.width, shown.height);
        show_scale(&ui);
        let window = ui.as_weak();
        let dpi_request = self.dpi_request.clone();
        self.watch.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                let Some(ui) = window.upgrade() else { return };
                if let Ok(text) = std::fs::read_to_string(&dpi_request) {
                    let _ = std::fs::remove_file(&dpi_request);
                    match text.trim().parse::<u32>() {
                        Ok(dpi) if (48..=960).contains(&dpi) => simulate_dpi_change(&ui, dpi),
                        _ => log::warn!("Ignored a DPI request that is no DPI: {text:?}"),
                    }
                }
                show_scale(&ui);
            },
        );
        *self.window.borrow_mut() = Some(ui);
        log::info!("The proof screen opened");
        Ok(())
    }

    fn drop_window(&self) {
        self.watch.stop();
        let window = self.window.borrow_mut().take();
        if let Some(ui) = window {
            let _ = ui.hide();
            drop(ui);
            log::info!("The proof screen closed; its window is destroyed");
        }
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

fn logical(width: f32, height: f32) -> Option<(u32, u32)> {
    (width >= 1.0 && height >= 1.0).then(|| (width.round() as u32, height.round() as u32))
}

/// Writes the window's scale into it ("Scale 150%"), so a picture and the
/// accessibility tree both say which scale they show.
fn show_scale(ui: &ProofWindow) {
    let percent = (ui.window().scale_factor() * 100.0).round() as i32;
    let text = format!("Scale {percent}%");
    if ui.get_scale_text() != text.as_str() {
        ui.set_scale_text(text.into());
    }
}

/// Brings the window to the front, with the keyboard focus.
fn reveal(ui: &ProofWindow) {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        crate::win::show_active(window);
        return;
    }
    if let Err(error) = ui.show() {
        log::warn!("The proof screen could not be shown: {error}");
    }
}

fn in_front(ui: &ProofWindow) -> bool {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        return crate::win::is_visible(window) && crate::win::is_foreground(window);
    }
    ui.window().is_visible()
}

/// Tells the window its monitor's DPI changed, as Windows does when a
/// window is dragged onto a monitor with another scale. Windows only.
fn simulate_dpi_change(ui: &ProofWindow, dpi: u32) {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        log::info!("Proof run: telling the window its DPI is now {dpi}");
        crate::win::send_dpi_changed(window, dpi);
        return;
    }
    let _ = ui;
    log::warn!("A DPI change to {dpi} can only be simulated on Windows");
}

fn with_screen(run: impl FnOnce(&Rc<Inner>)) {
    SCREEN.with(|screen| {
        if let Some(inner) = screen.borrow().as_ref() {
            run(inner);
        }
    });
}

/// The proof screen for the host: every call is carried out on the UI
/// thread.
pub struct ProofPort {
    size: Size,
}

impl WindowPort for ProofPort {
    fn open(&self, _route: Option<&str>) -> Result<(), CommandError> {
        slint::invoke_from_event_loop(|| {
            with_screen(|screen| {
                if let Err(error) = screen.open() {
                    log::warn!("The proof screen could not be opened: {error}");
                }
            });
        })
        .map_err(|_| no_main_window())
    }

    fn toggle(&self) -> Result<(), CommandError> {
        slint::invoke_from_event_loop(|| {
            with_screen(|screen| {
                let front = screen.window.borrow().as_ref().is_some_and(in_front);
                if front {
                    screen.drop_window();
                } else if let Err(error) = screen.open() {
                    log::warn!("The proof screen could not be opened: {error}");
                }
            });
        })
        .map_err(|_| no_main_window())
    }

    fn logical_size(&self) -> Option<(u32, u32)> {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn quit(&self) {
        // Fails only when no event loop ever ran; then there is none to end.
        let _ = slint::quit_event_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_filters_by_text_and_by_note() {
        let rows = fixture_rows();
        assert_eq!(rows.len(), 24);
        assert_eq!(filter(&rows, "", false).len(), 24);
        assert_eq!(filter(&rows, "", true).len(), 8);
        let dentist = filter(&rows, "DENTIST", false);
        assert_eq!(dentist.len(), 2);
        assert!(dentist.iter().all(|row| row.text.contains("dentist")));
        assert_eq!(filter(&rows, "dictation 24", false).len(), 1);
        assert!(filter(&rows, "no such words", false).is_empty());
    }
}
