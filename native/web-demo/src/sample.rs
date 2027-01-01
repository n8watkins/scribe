//! The demo's sample data and its scripted dictation.
//!
//! The sample data is the pages' own fixture engines (each page's
//! `fixtures.rs`, which the shell's proofs and golden pictures run on),
//! loaded with the demo's own words, history and settings (`data.rs`), one
//! set shared by every page. Nothing here records,
//! transcribes, reads or writes a file, or touches the network.
//!
//! The scripted dictation sends the engine's own events
//! (`scribe_core::events::CoreEvent`) in the order the engine sends them
//! for a dictation, to the open page and the pill, as the shell's state
//! hands them on on Windows: the state goes to Recording, the microphone
//! level ticks, the live words grow, then Transcribing, then the
//! transcript, saved to the sample history, and Ready.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use scribe_core::app_state::{AppStateSnapshot, AppStatus};
use scribe_core::audio::{AudioLevelEvent, RecordingSessionInfo};
use scribe_core::dictation::{DictationResult, DictationStatus};
use scribe_core::events::CoreEvent;
use scribe_core::incremental::PartialTranscriptEvent;
use scribe_core::settings::{AppSettings, OutputMode, PasteMethod};
use scribe_core::transcript::Transcript;
use slint::{ComponentHandle, Timer, TimerMode};
use wasm_bindgen::prelude::*;

use crate::clock::Instant;
use crate::data::{self, DemoHistory};
use crate::frame::{self, Frame};
use crate::nav::Page;
use crate::pages::{
    appearance::fixtures::FixtureAppearance,
    dictation_page::engine::DictationSettings,
    dictation_page::fixtures::FixtureDictation,
    general::engine::GeneralSettings,
    general::fixtures::FixtureGeneral,
    history::{fixtures::FixtureHistory, model::Tab},
    home::fixtures::FixtureHome,
    hotkeys::fixtures::FixtureHotkeys,
    models::engine::ModelsSettings,
    models::fixtures::FixtureModels,
    stats::fixtures::FixtureStats,
    words::fixtures::FixtureWords,
};
use crate::pill::PillSettings;
use crate::pill_canvas::Pill;
use crate::ui::{Dictation, Theme};

/// The words the scripted dictation "hears".
pub const SAMPLE_TEXT: &str = "Remind me to send Maya the slides before Thursday's review, \
and ask whether the venue has a projector.";
/// How many entries the sample history starts with.
const HISTORY_SIZE: usize = 12;
/// The microphone level's pace while recording, as the engine sends it.
const LEVEL_EVERY: Duration = Duration::from_millis(50);
/// How long the scripted recording lasts unless stopped.
const RECORD_FOR: Duration = Duration::from_millis(4200);
/// How long "Transcribing" shows.
const TRANSCRIBE_FOR: Duration = Duration::from_millis(900);
/// How long "Done" shows before Idle.
const READY_FOR: Duration = Duration::from_millis(1500);
/// How long every live word shows before the recording stops.
const LAST_WORDS_FOR: Duration = Duration::from_millis(1500);
/// The session's id, as the engine names one.
const SESSION: &str = "demo-session";

/// The pages' sample engines, made once and kept while pages come and go,
/// as the shell keeps its proof run's fixtures.
pub struct Engines {
    pub home: Arc<FixtureHome>,
    pub history: Arc<DemoHistory>,
    pub stats: Arc<FixtureStats>,
    pub words: Arc<FixtureWords>,
    pub models: Arc<FixtureModels>,
    pub hotkeys: Arc<FixtureHotkeys>,
    pub appearance: Arc<FixtureAppearance>,
    pub dictation: Arc<FixtureDictation>,
    pub general: Arc<FixtureGeneral>,
}

impl Engines {
    fn new() -> Self {
        // A page's own saves announce themselves as the engine's do
        // (`scribe:settings-changed`), on the event loop's next turn.
        let emit = |event: &scribe_core::events::CoreEvent| {
            let event = event.clone();
            let _ = slint::invoke_from_event_loop(move || with(|demo| demo.on_event(&event)));
        };
        Self {
            home: Arc::new(FixtureHome::new(None)),
            history: Arc::new(DemoHistory(Arc::new(FixtureHistory::new(0, None)))),
            stats: Arc::new(FixtureStats::new(None)),
            words: Arc::new(FixtureWords::new(None)),
            models: Arc::new(FixtureModels::new(None).with_emit(emit)),
            hotkeys: Arc::new(FixtureHotkeys::new(None)),
            appearance: Arc::new(FixtureAppearance::new(None).with_emit(emit)),
            dictation: Arc::new(FixtureDictation::new(None)),
            general: Arc::new(FixtureGeneral::new(None)),
        }
    }

    /// The demo's data (`data.rs`), as the page first shows it: one set of
    /// settings on every page, the demo's words, and Home counting the
    /// history it sits beside.
    pub fn load(&self) {
        let settings = data::settings();
        self.appearance.set_settings(settings.clone());
        self.words.set_scene(&data::words_scene());
        self.dictation
            .set_settings(DictationSettings::from_settings(&settings));
        self.models
            .set_settings(ModelsSettings::from_settings(&settings));
        self.general
            .set_settings(GeneralSettings::from_settings(&settings));
        self.hotkeys.set_hotkeys(settings.hotkeys.clone());
        // Notes get their summaries from a local AI, so its hotkey
        // (Transform selection) is on as Home lists it.
        self.hotkeys.set_local_ai(settings.notes_analysis_enabled);
        self.hotkeys.set_listening(settings.listening_set_up);
        let history = data::history(HISTORY_SIZE);
        self.history.set_transcripts(history.clone());
        let stats = data::stats(&history);
        let usage = data::usage(&stats);
        self.stats.edit(|read| *read = usage.clone());
        self.home.edit(|state| {
            state.settings = settings;
            state.replacements.rows = data::replacements().len();
            state.replacements.skipped = 0;
            state.last = data::last(&history);
            state.stats = stats;
            state.today = usage.today;
            state.days = Some(data::usage_days(&usage));
        });
    }
}

/// Where the scripted dictation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Recording,
    Transcribing,
    Ready,
}

pub struct Demo {
    frame: Rc<Frame>,
    pill: Rc<Pill>,
    /// The settings the window and the pill show (theme, pill).
    settings: RefCell<AppSettings>,
    phase: Cell<Phase>,
    /// When the current phase began.
    since: Cell<Instant>,
    /// Stop the script halfway through its live words (the `live` scene).
    hold_live: Cell<bool>,
    /// The live words sent so far.
    words_shown: Cell<usize>,
    /// Every live-word count sent in this dictation, in order (for the
    /// page's tests, `data-live-words-seen`).
    words_seen: RefCell<Vec<usize>>,
    /// When the last live word showed.
    all_words_at: Cell<Option<Instant>>,
    /// The waveform's clock.
    voice_ms: Cell<u64>,
    /// How many dictations the script has made (each a new transcript).
    made: Cell<usize>,
    ticker: Timer,
    scene: RefCell<String>,
}

thread_local! {
    static DEMO: RefCell<Option<Rc<Demo>>> = const { RefCell::new(None) };
}

/// Runs `f` on the demo, once it runs.
pub fn with(f: impl FnOnce(&Demo)) {
    let demo = DEMO.with(|demo| demo.borrow().clone());
    if let Some(demo) = demo {
        f(&demo);
    }
}

/// The page's side: the pill's canvas, and how the demo is doing as the
/// canvas's `data-` attributes and two events, which the page and the
/// tests read (no Slint API reaches the page).
#[wasm_bindgen(inline_js = r#"
export function page_pill(on, width, height) {
  const pill = document.getElementById("pill");
  if (!pill) return;
  pill.dataset.width = String(width);
  pill.dataset.height = String(height);
  pill.style.setProperty("--pill-w", width + "px");
  pill.style.setProperty("--pill-h", height + "px");
  pill.classList.toggle("shown", !!on);
  const canvas = document.getElementById("canvas");
  if (canvas) canvas.dataset.pill = on ? "shown" : "hidden";
}
export function page_state(name, value) {
  const canvas = document.getElementById("canvas");
  if (canvas && canvas.dataset[name] !== value) canvas.dataset[name] = value;
}
export function page_copy(to, from) {
  const canvas = document.getElementById("canvas");
  if (canvas) canvas.dataset[to] = canvas.dataset[from] ?? "";
}
export function page_ready() {
  const canvas = document.getElementById("canvas");
  if (!canvas) return;
  canvas.dataset.ready = "true";
  canvas.dispatchEvent(new CustomEvent("scribe-demo-ready", { bubbles: true }));
}
export function page_failed(message) {
  const canvas = document.getElementById("canvas");
  if (!canvas) return;
  canvas.dataset.failed = "true";
  canvas.dispatchEvent(new CustomEvent("scribe-demo-error", { bubbles: true, detail: message }));
}
"#)]
extern "C" {
    pub fn page_pill(on: bool, width: f32, height: f32);
    pub fn page_state(name: &str, value: &str);
    fn page_copy(to: &str, from: &str);
    fn page_ready();
    fn page_failed(message: &str);
}

/// The live-word counts a scripted dictation sends, one a step, in order:
/// the last a step before the recording's time is up. Held (the `live`
/// scene), it stops at half the words, mid-sentence.
fn live_plan(words: usize, hold: bool) -> Vec<usize> {
    let steps = (RECORD_FOR.as_millis() / 700) as usize - 1;
    let most = if hold { words.div_ceil(2) } else { words };
    let mut plan: Vec<usize> = (1..=steps)
        .map(|step| (words * step / steps).min(most))
        .collect();
    plan.dedup();
    plan.retain(|&count| count > 0);
    plan
}

/// Counts as the page's data writes them: `3 7 10`.
fn joined(counts: &[usize]) -> String {
    counts
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Starts the demo: the window on Home, the pill hidden until a dictation.
pub fn run() -> Result<(), slint::PlatformError> {
    std::panic::set_hook(Box::new(|info| {
        console_error_panic_hook::hook(info);
        page_failed(&info.to_string());
    }));
    select_backend()?;
    let engines = Engines::new();
    engines.load();
    let settings = engines.appearance.stored();

    let frame = Frame::new(engines)?;
    frame.use_bundled_font();
    frame.apply_settings(&settings);
    // The main window first: it takes `<canvas id="canvas">`, and every
    // window after it the pill's canvas (`select_backend`).
    frame.ui.show()?;
    frame
        .ui
        .window()
        .set_size(slint::LogicalSize::new(1120.0, 760.0));
    frame::set_scale(&frame.ui);

    let pill = Pill::new(PillSettings::from(&settings))?;
    {
        let t = pill.window().global::<Theme>();
        t.set_font_family("Inter".into());
        t.set_ascent(1984.0 / 2048.0);
        t.set_descent(494.0 / 2048.0);
        t.set_static_weights(false);
    }
    // Shown once and kept: the page shows or hides its canvas.
    page_pill(false, 0.0, 0.0);
    pill.window().show()?;

    let demo = Rc::new(Demo {
        frame,
        pill,
        settings: RefCell::new(settings),
        phase: Cell::new(Phase::Idle),
        since: Cell::new(Instant::now()),
        hold_live: Cell::new(false),
        words_shown: Cell::new(0),
        words_seen: RefCell::new(Vec::new()),
        all_words_at: Cell::new(None),
        voice_ms: Cell::new(0),
        made: Cell::new(0),
        ticker: Timer::default(),
        scene: RefCell::new("home".into()),
    });
    DEMO.with(|d| *d.borrow_mut() = Some(demo.clone()));
    demo.dictation_state(AppStatus::Idle);
    demo.frame.navigate(Page::Home);
    demo.report();
    // Ready once the first frame is drawn.
    Timer::single_shot(Duration::from_millis(50), page_ready);
    // On the web this hands the loop to the browser and leaves with the
    // exception winit uses for control flow (the page ignores it).
    slint::run_event_loop()
}

/// The winit backend, as the shell's, with FemtoVG (WebGL): the first
/// window draws in `<canvas id="canvas">` (Slint's own choice), every later
/// one, the pill, in `<canvas id="pill">`.
fn select_backend() -> Result<(), slint::PlatformError> {
    thread_local! {
        static MADE: Cell<usize> = const { Cell::new(0) };
    }
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .with_winit_window_attributes_hook(|attributes| {
            use slint::winit_030::winit::platform::web::WindowAttributesExtWebSys;
            use wasm_bindgen::JsCast;
            let made = MADE.with(|m| m.replace(m.get() + 1));
            let attributes = attributes.with_active(false);
            if made == 0 {
                return attributes;
            }
            let pill = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id("pill-canvas"))
                .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok());
            attributes.with_canvas(pill)
        })
        .select()
}

impl Demo {
    /// An engine event, to the open page and the pill; the settings' look
    /// to the window.
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::SettingsChanged(settings) = event {
            *self.settings.borrow_mut() = settings.clone();
            // Home reads the settings from its engine too: keep it on the
            // one set every page reads.
            with_engines(&self.frame, |e| {
                let vocabulary = e.words.stored().vocabulary;
                e.home.edit(|state| {
                    state.settings = settings.clone();
                    // The Words page keeps the custom words.
                    state.settings.vocabulary_prompt = vocabulary;
                });
            });
            self.frame.apply_settings(settings);
            self.pill.set_settings(PillSettings::from(settings));
            self.report();
        }
        if let CoreEvent::AppState(snapshot) = event {
            self.show_dictation(&snapshot.status);
        }
        self.frame.on_event(event);
        self.pill.on_event(event);
    }

    /// A scene of the build page's story; unknown ids show Home.
    pub fn set_scene(&self, id: &str) {
        self.cancel();
        *self.scene.borrow_mut() = id.to_string();
        match id {
            "dictate" => {
                self.frame.navigate(Page::Home);
                self.dictate();
            }
            "live" => {
                self.frame.navigate(Page::Home);
                self.hold_live.set(true);
                self.dictate();
            }
            "history" => self.frame.open_history(Tab::Dictations),
            "notes" => self.frame.open_history(Tab::Notes),
            "models" => self.frame.navigate(Page::ModelsLanguage),
            "words" => self.frame.navigate(Page::Words),
            "themes" => self.frame.navigate(Page::Appearance),
            "hotkeys" => self.frame.navigate(Page::Hotkeys),
            "dictation" => self.frame.navigate(Page::Dictation),
            "general" => self.frame.navigate(Page::General),
            _ => {
                *self.scene.borrow_mut() = "home".into();
                self.frame.navigate(Page::Home);
            }
        }
        self.report();
    }

    /// A dictation under way ends without a transcript, as Discard ends
    /// it, and the pill's confirmation goes: a scene starts from Idle.
    fn cancel(&self) {
        let busy = self.phase.get() != Phase::Idle;
        self.stop_script();
        self.hold_live.set(false);
        if busy {
            self.dictation_state(AppStatus::Idle);
        }
        self.pill.reset();
    }

    /// Everything as the page first showed it.
    pub fn reset(&self) {
        self.cancel();
        // The data as at the start: the scripted dictations go.
        with_engines(&self.frame, Engines::load);
        self.made.set(0);
        *self.settings.borrow_mut() = data::settings();
        self.frame.reset();
        *self.scene.borrow_mut() = "home".into();
        self.set_theme("midnight");
        self.report();
    }

    /// One of Scribe's themes by its setting's name, saved as Appearance
    /// saves it (to the sample settings) and announced as the engine does.
    pub fn set_theme(&self, name: &str) {
        let name = match name {
            "midnight" | "ocean" | "slate" | "emerald" | "violet" | "daylight" | "custom" => name,
            _ => "midnight",
        };
        let mut settings = self.settings.borrow().clone();
        settings.theme = name.into();
        with_engines(&self.frame, |e| e.appearance.set_settings(settings.clone()));
        self.on_event(&CoreEvent::SettingsChanged(settings));
    }

    /// The title bar's Start, or the page's `dictate()`: a scripted
    /// dictation from the start.
    pub fn dictate(&self) {
        if self.phase.get() == Phase::Recording {
            return;
        }
        self.stop_script();
        self.phase.set(Phase::Recording);
        self.since.set(Instant::now());
        self.words_shown.set(0);
        self.words_seen.borrow_mut().clear();
        self.all_words_at.set(None);
        // For the page's tests: the live-word counts the script will send
        // (`data-live-words-plan`), and those it has sent so far.
        let plan = live_plan(SAMPLE_TEXT.split_whitespace().count(), self.hold_live.get());
        page_state("liveWordsPlan", &joined(&plan));
        page_state("liveWordsSeen", "");
        page_state("liveWordsAtStop", "");
        page_state("pillFitsAtStop", "");
        self.dictation_state(AppStatus::Recording);
        self.on_event(&CoreEvent::RecordingStarted(RecordingSessionInfo {
            session_id: SESSION.into(),
            microphone_id: "demo-mic".into(),
            // The microphone Home's card names.
            microphone_name: "Microphone (Realtek(R) Audio)".into(),
            sample_rate: 16_000,
            channels: 1,
            started_at: Utc::now(),
            max_duration_ms: 120_000,
            is_test_clip: false,
            is_note: false,
            is_transform: false,
            microphone_fallback: false,
        }));
        self.ticker
            .start(TimerMode::Repeated, LEVEL_EVERY, || with(Demo::tick));
        self.report();
    }

    /// The title bar's Stop, or a click on the pill: on to Transcribing.
    pub fn stop(&self) {
        if self.phase.get() == Phase::Recording {
            self.hold_live.set(false);
            self.to_transcribing();
        }
    }

    /// The title bar's Discard: the recording is dropped, nothing is saved.
    pub fn discard(&self) {
        if self.phase.get() == Phase::Recording {
            self.stop_script();
            self.dictation_state(AppStatus::Idle);
            self.report();
        }
    }

    fn tick(&self) {
        // The page's clock, not a count of ticks: a busy or background tab
        // runs timers late, and the script keeps its pace anyway.
        let elapsed = self.since.get().elapsed();
        match self.phase.get() {
            Phase::Recording => self.recording_tick(elapsed),
            Phase::Transcribing if elapsed >= TRANSCRIBE_FOR => self.transcribed(),
            Phase::Ready if elapsed >= READY_FOR => {
                self.stop_script();
                self.dictation_state(AppStatus::Idle);
                self.report();
            }
            _ => {}
        }
    }

    fn recording_tick(&self, elapsed: Duration) {
        // The voice's own clock, which runs on while the `live` scene holds
        // the words.
        let voice = self.voice_ms.get() + LEVEL_EVERY.as_millis() as u64;
        self.voice_ms.set(voice);
        let ms = voice as f32;
        // A speaking voice: syllables over a slower phrase swell.
        let syllable = (ms / 90.0).sin().abs();
        let phrase = 0.55 + 0.45 * (ms / 700.0).sin();
        let rms = 0.012 + 0.05 * syllable * phrase;
        self.on_event(&CoreEvent::AudioLevel(AudioLevelEvent {
            session_id: SESSION.into(),
            level: (rms / 0.07).min(1.0),
            peak: (rms * 2.2).min(1.0),
            rms,
        }));
        // The live words, a few more every 700 ms, as the incremental
        // transcription sends them; the last of them a step before the
        // recording stops, so the pill grows to them while it is recording
        // (the text box shows only then). One step a tick at most: a page
        // whose timers run late still shows every step, only later.
        let words: Vec<&str> = SAMPLE_TEXT.split_whitespace().collect();
        let plan = live_plan(words.len(), self.hold_live.get());
        let step = (elapsed.as_millis() / 700) as usize;
        let shown = self.words_shown.get();
        let next = plan.iter().position(|&count| count > shown);
        if let Some(index) = next.filter(|&index| step > index) {
            let count = plan[index];
            self.words_shown.set(count);
            self.on_event(&CoreEvent::PartialTranscript(PartialTranscriptEvent {
                session_id: SESSION.into(),
                text: words[..count].join(" "),
                segments: index as u32 + 1,
                finalized: false,
            }));
            page_state("liveWords", &count.to_string());
            let mut seen = self.words_seen.borrow_mut();
            seen.push(count);
            page_state("liveWordsSeen", &joined(&seen));
            if count == words.len() {
                self.all_words_at.set(Some(Instant::now()));
            }
        }
        // It stops once its time is up and every word has shown for a
        // while, even on a page whose timers run late.
        let all_shown = self
            .all_words_at
            .get()
            .is_some_and(|at| at.elapsed() >= LAST_WORDS_FOR);
        if !self.hold_live.get() && elapsed >= RECORD_FOR && all_shown {
            self.to_transcribing();
        }
    }

    fn to_transcribing(&self) {
        // For the page and its tests: the live words, and whether the pill's
        // box held them, as the recording ended (a slow page may not look
        // in the 1.5 s every word shows).
        page_state("liveWordsAtStop", &self.words_shown.get().to_string());
        page_copy("pillFitsAtStop", "pillFits");
        self.phase.set(Phase::Transcribing);
        self.since.set(Instant::now());
        self.dictation_state(AppStatus::Transcribing);
        self.report();
    }

    /// The transcript: saved to the sample history (and Home's last
    /// transcript), announced, then Ready.
    fn transcribed(&self) {
        let made = self.made.get() + 1;
        self.made.set(made);
        // On the sample history's day, after it (`data::now`).
        let now = data::dictated_at(made);
        let words = SAMPLE_TEXT.split_whitespace().count() as u32;
        let transcript = Transcript {
            id: format!("demo{made:04}"),
            text: SAMPLE_TEXT.into(),
            created_at: now,
            duration_ms: Some(RECORD_FOR.as_millis() as u32),
            word_count: words,
            character_count: SAMPLE_TEXT.chars().count() as u32,
            model_id: Some("small.en-q5_1".into()),
            language: Some("en".into()),
            output_mode: Some(OutputMode::AutoPaste),
            paste_method: Some(PasteMethod::ClipboardPaste),
            transcription_latency_ms: Some(TRANSCRIBE_FOR.as_millis() as u32),
            audio_path: None,
            is_note: false,
            analysis: None,
            analysis_model: None,
            analysis_created_at: None,
            started_at: None,
            stopped_at: None,
            utc_offset_minutes: None,
            origin: None,
            saved_by: None,
        };
        with_engines(&self.frame, |e| {
            e.history.add(transcript.clone());
            e.home.edit(|state| {
                state.last = Some(transcript.clone());
                state.stats.words_today += words;
                state.stats.dictations_today += 1;
                state.stats.total_words_transcribed += u64::from(words);
                let usage = data::usage(&state.stats);
                state.days = Some(data::usage_days(&usage));
                e.stats.edit(|read| *read = usage);
            });
        });
        self.on_event(&CoreEvent::PartialTranscript(PartialTranscriptEvent {
            session_id: SESSION.into(),
            text: SAMPLE_TEXT.into(),
            segments: 6,
            finalized: true,
        }));
        self.on_event(&CoreEvent::DictationTranscribed(DictationResult {
            session_id: SESSION.into(),
            status: DictationStatus::Saved,
            transcript,
            model_id: "small.en-q5_1".into(),
            duration_ms: RECORD_FOR.as_millis() as u64,
            transcription_latency_ms: TRANSCRIBE_FOR.as_millis() as u32,
        }));
        self.phase.set(Phase::Ready);
        self.since.set(Instant::now());
        self.dictation_state(AppStatus::Ready);
        self.report();
    }

    fn stop_script(&self) {
        self.ticker.stop();
        self.phase.set(Phase::Idle);
        self.since.set(Instant::now());
    }

    /// The engine's state, as `scribe:app-state` sends it; Home's sample
    /// status follows, as the engine's own would.
    fn dictation_state(&self, status: AppStatus) {
        with_engines(&self.frame, |e| {
            e.home.edit(|state| state.status = status.clone())
        });
        self.on_event(&CoreEvent::AppState(AppStateSnapshot {
            status,
            error: None,
            updated_at: Utc::now(),
        }));
    }

    /// The title bar's Start and Stop (`window.rs`'s `dictation_of`).
    fn show_dictation(&self, status: &AppStatus) {
        let (dictation, can_start) = match status {
            AppStatus::Recording => (Dictation::Recording, false),
            AppStatus::Idle | AppStatus::Ready | AppStatus::Error => (Dictation::Idle, true),
            _ => (Dictation::Idle, false),
        };
        self.frame.show_dictation(dictation, can_start);
    }

    /// How the demo is doing, on the canvas for the page and the tests.
    fn report(&self) {
        page_state("scene", &self.scene.borrow());
        page_state("page", self.frame.page().label());
        page_state("theme", &self.settings.borrow().theme);
        page_state(
            "dictation",
            match self.phase.get() {
                Phase::Idle => "idle",
                Phase::Recording => "recording",
                Phase::Transcribing => "transcribing",
                Phase::Ready => "ready",
            },
        );
        page_state("dictations", &self.made.get().to_string());
        page_state("liveWords", &self.words_shown.get().to_string());
        page_state("history", &self.frame.engines().history.count().to_string());
    }
}

fn with_engines(frame: &Frame, f: impl FnOnce(&Engines)) {
    f(frame.engines());
}
