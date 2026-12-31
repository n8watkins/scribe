//! The main window (Stage 3 of `docs/NATIVE-PHASE3.md`): today's frame
//! (`app/src/App.tsx`) with its title bar, sidebar, settings search, top bar
//! and dialogs, and every page an empty, titled placeholder until Stage 4.
//!
//! The window exists only while it is open. Closing it (the title bar's
//! close button, Alt+F4, the dashboard hotkey) destroys it, so its memory
//! goes back, and the shell stays in the tray; with "Minimize to tray" off,
//! closing it quits Scribe, as today. Opening it again builds it anew, at
//! the place and size it had, and on the page it showed.
//!
//! It takes the focus only when the user asked for it (a second launch, the
//! tray's "Open Scribe", the dashboard hotkey): Slint activates a window it
//! shows, so it is created inactive and brought forward with Windows calls
//! (`win`).
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use scribe_core::{
    ambient::pages::{DELETE_LAST_ROUTE, SET_UP_ROUTE},
    app_state::{AppStateSnapshot, AppStatus},
    core::CoreCell,
    dictation_worker::{self, Intent},
    error::CommandError,
    events::CoreEvent,
    host::no_main_window,
    incremental::PartialTranscriptEvent,
    settings::{AppSettings, CustomTheme},
};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::host::WindowPort;
use crate::nav::{self, Page};
use crate::pages::{
    self,
    about::{AboutController, engine::AboutEngine, fixtures::FixtureAbout, model::Tab as AboutTab},
    appearance::{
        AppearanceController, WeakAppearance,
        engine::{AppearanceEngine, CoreAppearance},
        fixtures::FixtureAppearance,
    },
    assistants::{
        AssistantsController, WeakAssistants,
        engine::{AssistantsEngine, CoreAssistants},
        fixtures::FixtureAssistants,
    },
    developer::{
        DeveloperController,
        engine::{CoreDeveloper, DeveloperEngine},
        fixtures::FixtureDeveloper,
    },
    dictation_page::{
        DictationController, WeakDictation,
        engine::{CoreDictation, DictationEngine},
        fixtures::FixtureDictation,
    },
    general::{
        GeneralController, WeakGeneral,
        engine::{CoreGeneral, GeneralEngine, Switch},
        fixtures::FixtureGeneral,
    },
    github_backup::{
        GitHubBackupController, Network, WeakGitHubBackup,
        engine::{CoreGitHubBackup, GitHubBackupEngine},
        fixtures::FixtureGitHubBackup,
    },
    history::{
        HistoryController, WeakHistory,
        engine::{CoreHistory, HistoryEngine},
        fixtures::{FixtureHistory, FixturePlayer},
        model::{Confirm, Tab, Zone},
        outstanding::Outstanding,
        player::{ClipPlayer, SoundPlayer},
        show::{OnConfirm, OnConfirmWith, PageShell},
    },
    home::{
        HomeController, WeakHome,
        engine::{CoreHome, HomeEngine},
        fixtures::FixtureHome,
    },
    hotkeys::{
        HotkeysController, WeakHotkeys,
        engine::{CoreHotkeys, HotkeysEngine},
        fixtures::FixtureHotkeys,
    },
    listening::{
        ListeningController, WeakListening,
        engine::{CoreListening, ListeningEngine},
        fixtures::FixtureListening,
    },
    local_ai::{
        Kept as LocalAiKept, LocalAiController, WeakLocalAi,
        engine::{CoreLocalAi, LocalAiEngine},
        fixtures::FixtureLocalAi,
    },
    microphone::{
        MicrophoneController, WeakMicrophone, engine::MicrophoneEngine, fixtures::FixtureMicrophone,
    },
    models::{
        ModelsController, WeakModels,
        engine::{CoreModels, ModelsEngine},
        fixtures::FixtureModels,
    },
    stats::{
        StatsController, WeakStats,
        engine::{CoreStats, StatsEngine},
        fixtures::FixtureStats,
    },
    timeline::{
        TimelineController,
        engine::{CoreTimeline, TimelineEngine},
        fixtures::FixtureTimeline,
        notices::WindowNotices,
    },
    transcribe::{
        FileDrag, TranscribeController,
        engine::{CoreTranscribe, TranscribeEngine},
        fixtures::FixtureTranscribe,
    },
    words::{
        WeakWords, WordsController,
        engine::{CoreWords, WordsEngine},
        fixtures::FixtureWords,
    },
    your_data::{
        WeakYourData, YourDataController,
        engine::{CoreYourData, YourDataEngine},
        fixtures::FixtureYourData,
    },
};
use crate::settings_search::{self, Entry};
use crate::state::ShellState;
use crate::toasts::{Toasts, engine::CoreToasts, model::Action};
use crate::ui::{
    AssistantsData, CustomColors, DialogSpec, Dictation, FrameSlots, HistoryData, IconName,
    NavEntry, NavGroup, NoteLinks, ScribeWindow, SearchHit, Theme, ThemeName,
};
use crate::update_view::fixtures::{self, FixtureEngine};
use crate::update_view::{self, CoreUpdates, UpdateEngine, UpdateScreens};

type Size = Arc<Mutex<Option<(u32, u32)>>>;

/// The file a Stage 3 proof run writes requests into (`--frame-proof`),
/// one per line, in the data folder: `theme <name>`, `custom <five hex
/// colors>`, `developer on|off`, `dialog confirm|danger|info`, `size <w>
/// <h>`, `page <name>`, and for the update screens `update <state>` (a
/// name [`fixtures::engine_state`] knows) and `whats-new on|off`; for the
/// History page `history empty|filled|fifty|long|words` (the fixture's
/// transcripts), `history-fail <message>` (its next command fails),
/// `history-dictated` (a dictation is saved), `history-change <id> <text>`
/// (an entry changes elsewhere, unheard by the page),
/// `history-analysis on|off`, `history-disabled on|off`, `history-player
/// hold|run`, and for pictures `history-query <text>`, `history-open <id>`,
/// `history-combine <id> <id>` and `history-delete <id>`; for the General
/// page `general-fail <message>` (its next save is refused) and
/// `general-flip <setting key> on|off`; for the Appearance page
/// `appearance-fail <message>` (its next command fails) and
/// `appearance-custom <five hex colors>` (its stored custom colors); for the
/// Hotkeys page `hotkeys-fail <message>` (its next command fails),
/// `hotkeys-refuse <shortcut>` (a shortcut Windows refuses) and
/// `hotkeys-local-ai on|off` (Transform selection registered); for the
/// Home page `home <scene>` (a scene [`FixtureHome`] knows), `home-fail
/// <command> <message>` (its next such command fails), `home-words <n>`
/// (the custom words become "Scribe" n times, and the open page hears an
/// engine event, so it reads again) and `home-live` (the open page hears
/// the fixture's dictation words); for the
/// GitHub backup page `github-backup <request>`
/// (`pages::github_backup::show::proof_request` lists them); for the
/// Your data page `your-data <request>`
/// (`pages::your_data::show::proof_request` lists them); for the
/// Assistants page `assistants <request>`
/// (`pages::assistants::show::proof_request` lists them); for the Stats
/// page `stats <request>` (`pages::stats::show::proof_request` lists
/// them); for the Timeline `timeline <request>`
/// (`pages::timeline::show::proof_request` lists them); for the Listening
/// page `listening <request>` (`pages::listening::fixtures::request` lists
/// them) and `listening-idle`; for the Transcribe a file page `transcribe <request>`
/// (`pages::transcribe::show::proof_request` lists them); `focus-report`
/// (the window's own focus and page, [`FOCUS_REPORT_FILE`]); for the
/// Developer page `developer-fail <message>`, `developer-unregistered
/// <count>`, `developer-hotkeys on|off`, `developer-flavor dev|stable`,
/// `developer-load` and `developer-idle`. Read and deleted by the shell.
/// A dialog's answer, and `developer-idle`'s, is written to
/// [`ANSWER_FILE`].
/// A proof run's update engine is [`FixtureEngine`], never the network, its
/// History engine [`FixtureHistory`], never a real history, and its General
/// engine [`FixtureGeneral`], never the real settings.
pub const REQUEST_FILE: &str = "frame-request.txt";
/// Where a proof run's dialog answer goes: `confirm` or `cancel`.
pub const ANSWER_FILE: &str = "frame-answer.txt";
/// Where a proof run's update engine ([`FixtureEngine`]) writes each command
/// it hears, one per line, in the data folder.
pub const UPDATE_CALLS_FILE: &str = "update-calls.txt";
/// Where a proof run's History engine and player ([`FixtureHistory`],
/// [`FixturePlayer`]) write each command they hear.
pub const HISTORY_CALLS_FILE: &str = "history-calls.txt";
/// Where a proof run's General engine ([`FixtureGeneral`]) writes each
/// command it hears.
pub const GENERAL_CALLS_FILE: &str = "general-calls.txt";
/// Where a proof run's About engine ([`FixtureAbout`]) writes each command
/// it hears. Its requests: `about-tab <id>` (a tab of the open page) and
/// `about-fail <message>` (its next command fails).
pub const ABOUT_CALLS_FILE: &str = "about-calls.txt";
/// Where a proof run's `focus-report` request writes what the window itself
/// says (not UI Automation): the open page and the focused element.
pub const FOCUS_REPORT_FILE: &str = "focus-report.txt";

/// The open page and Slint's own keyboard focus, one `key: value` a line:
/// `page`, and `focus` as the focused element's box in window coordinates
/// (logical px), its index in its component and its component's address,
/// or `none`. A proof compares it with what UI Automation reports, which
/// can lag after a page goes (Slint issue #13670).
fn focus_report(ui: &ScribeWindow, page: Page) -> String {
    use slint::private_unstable_api::re_exports::{LogicalPoint, WindowInner, vtable};
    let inner = WindowInner::from_pub(ui.window());
    let focus = match inner.focus_item.borrow().upgrade() {
        Some(item) => {
            let rect = item.geometry();
            let origin = item.map_to_window(LogicalPoint::new(0.0, 0.0));
            format!(
                "{:.1},{:.1},{:.1},{:.1} item {} of component {:p} visible {}",
                origin.x,
                origin.y,
                rect.size.width,
                rect.size.height,
                item.index(),
                vtable::VRef::as_ptr(vtable::VRc::borrow(item.item_tree())).as_ptr(),
                item.is_visible(),
            )
        }
        None => "none".to_string(),
    };
    format!(
        "page: {}\nkind: {:?}\nfocus: {focus}\n",
        page.label(),
        ui.get_page_kind()
    )
}

/// Leaves Slint's keyboard focus at none with the window still active: the
/// state a page that took the focused control away left behind in #236
/// ("Takeover diagnosis"), on demand, for Stage 6's lost-keys check.
fn clear_focus(ui: &ScribeWindow) {
    use slint::private_unstable_api::re_exports::{FocusReason, WindowInner};
    let inner = WindowInner::from_pub(ui.window());
    let focused = inner.focus_item.borrow().upgrade();
    if let Some(item) = focused {
        inner.set_focus_item(&item, false, FocusReason::Programmatic);
    }
}

/// Where a proof run's Words engine ([`FixtureWords`]) writes each command
/// it hears. Its requests are `words <…>` (`pages::words::proof_request`).
pub const WORDS_CALLS_FILE: &str = "words-calls.txt";
/// Where a proof run's Hotkeys engine ([`FixtureHotkeys`]) writes each
/// command it hears; it never registers a hotkey.
pub const HOTKEYS_CALLS_FILE: &str = "hotkeys-calls.txt";
/// Where a proof run's Dictation page engine ([`FixtureDictation`]) writes
/// each command it hears; its requests are `dictation-page …`
/// (`pages::dictation_page::fixtures::request`).
pub const DICTATION_PAGE_CALLS_FILE: &str = "dictation-page-calls.txt";
/// Where a proof run's Appearance engine ([`FixtureAppearance`]) writes each
/// command it hears.
pub const APPEARANCE_CALLS_FILE: &str = "appearance-calls.txt";
/// Where a proof run's GitHub backup engine ([`FixtureGitHubBackup`])
/// writes each command it hears.
pub const GITHUB_BACKUP_CALLS_FILE: &str = "github-backup-calls.txt";
/// Where a proof run's Models and language engine ([`FixtureModels`])
/// writes each command it hears.
pub const MODELS_CALLS_FILE: &str = "models-calls.txt";
/// Where a proof run's Home engine ([`FixtureHome`]) writes each command it
/// hears (never a transcript's text).
pub const HOME_CALLS_FILE: &str = "home-calls.txt";
/// Where a proof run's Your data engine ([`FixtureYourData`]) writes each
/// command it hears.
pub const YOUR_DATA_CALLS_FILE: &str = "your-data-calls.txt";
/// Where a proof run's Timeline ([`FixtureTimeline`]) and its player write
/// each command they get, one per line, in the data folder.
pub const TIMELINE_CALLS_FILE: &str = "timeline-calls.txt";

/// Where a proof run's Assistants engine ([`FixtureAssistants`]) writes
/// each command it hears (never a key).
pub const ASSISTANTS_CALLS_FILE: &str = "assistants-calls.txt";
/// Where a proof run's Stats engine ([`FixtureStats`]) writes each command
/// it hears.
pub const STATS_CALLS_FILE: &str = "stats-calls.txt";
/// Where a proof run's Transcribe a file engine ([`FixtureTranscribe`])
/// writes each command it hears.
pub const TRANSCRIBE_CALLS_FILE: &str = "transcribe-calls.txt";
/// Where a proof run's Microphone engine and player ([`FixtureMicrophone`])
/// write each command they hear; its requests are `microphone…` lines
/// (`pages::microphone::fixtures::request`).
pub const MICROPHONE_CALLS_FILE: &str = "microphone-calls.txt";
/// Where a proof run's Listening engine ([`FixtureListening`]) writes each
/// command it hears; its requests are `listening …` lines
/// (`pages::listening::fixtures::request`).
pub const LISTENING_CALLS_FILE: &str = "listening-calls.txt";
/// Where a proof run's Developer engine ([`FixtureDeveloper`]) writes each
/// command it hears.
pub const DEVELOPER_CALLS_FILE: &str = "developer-calls.txt";
/// Where a proof run's Local AI engine ([`FixtureLocalAi`]) writes each
/// command it hears.
pub const LOCAL_AI_CALLS_FILE: &str = "local-ai-calls.txt";

/// The winit backend with the software renderer, the only one this build
/// links (Traybay's D41). Windows are created without the focus; the pill's,
/// the listening mark's and its question's also off screen, frameless and
/// see-through (`floating`); a frameless window (the main one) with Windows' shadow,
/// which also gives it rounded corners on Windows 11, as today's has.
pub fn select_backend() -> Result<(), slint::PlatformError> {
    WINIT.store(true, std::sync::atomic::Ordering::SeqCst);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| {
            if crate::pill_window::creating()
                || crate::mark_window::creating()
                || crate::question_window::creating()
            {
                crate::floating::window_attributes(attributes)
            } else if CREATING_FRAME.get() {
                // The main window: unseen until it has its frame
                // (`win::frame_window`, which also keeps the shadow).
                #[cfg(windows)]
                let attributes = {
                    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
                    attributes.with_undecorated_shadow(true)
                };
                attributes.with_active(false).with_visible(false)
            } else {
                attributes.with_active(false)
            }
        })
        .select()
}

/// Set once the shell chose the winit backend: its windows are native
/// windows, which the Windows calls (`win`) reach. Never set in tests on
/// Slint's headless platform.
static WINIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the shell's windows are winit's (see [`select_backend`]).
pub fn on_winit() -> bool {
    WINIT.load(std::sync::atomic::Ordering::SeqCst)
}

/// What the frame takes from the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub theme: String,
    pub custom: CustomTheme,
    pub developer: bool,
    pub minimize_to_tray: bool,
    /// Appearance > Window size, in logical pixels.
    pub saved_size: Option<(f64, f64)>,
}

impl Look {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            theme: settings.theme.clone(),
            custom: settings.custom_theme.clone(),
            developer: settings.developer_settings_enabled,
            minimize_to_tray: settings.minimize_to_tray,
            saved_size: crate::placement::saved_size(
                settings.window_width,
                settings.window_height,
                settings.window_size_logical,
            ),
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// The theme a setting names; an unknown or empty one is the default, as
/// today's `data-theme` falls back to Midnight.
pub fn theme_name(theme: &str) -> ThemeName {
    match theme {
        "ocean" => ThemeName::Ocean,
        "slate" => ThemeName::Slate,
        "emerald" => ThemeName::Emerald,
        "violet" => ThemeName::Violet,
        "daylight" => ThemeName::Daylight,
        "custom" => ThemeName::Custom,
        _ => ThemeName::Midnight,
    }
}

fn color(hex: &str, fallback: (u8, u8, u8)) -> slint::Color {
    let (r, g, b) = crate::pill::hex_rgb(hex).unwrap_or(fallback);
    slint::Color::from_rgb_u8(r, g, b)
}

/// The custom theme's five colors; one that is not a color keeps the
/// default custom theme's.
pub fn custom_colors(custom: &CustomTheme) -> CustomColors {
    let fallback = CustomTheme::default();
    let pick = |value: &str, default: &str| {
        color(value, crate::pill::hex_rgb(default).unwrap_or((0, 0, 0)))
    };
    CustomColors {
        background: pick(&custom.background, &fallback.background),
        surface: pick(&custom.surface, &fallback.surface),
        accent: pick(&custom.accent, &fallback.accent),
        text: pick(&custom.text, &fallback.text),
        text_muted: pick(&custom.text_muted, &fallback.text_muted),
    }
}

/// Writes the theme into a window: its palette, and the custom colors.
pub fn apply_look(ui: &ScribeWindow, look: &Look) {
    let theme = ui.global::<Theme>();
    theme.set_name(theme_name(&look.theme));
    theme.set_custom(custom_colors(&look.custom));
}

/// The text stroke (`Theme.text-stroke`, logical pixels) that brings
/// regular text to the weight WebView2 draws it at, at a window scale:
/// half a device pixel below 125%, three eighths from there up (Slint
/// rounds a stroke to eighths of a device pixel). Measured on Windows in
/// the Stage 3 look proof: without it the sidebar's entries had 67% (at
/// 100%) and 79% (at 150%) of today's ink, and dimmer; with it 97% and
/// 102%. Only the shell's Windows window uses it: the golden pictures
/// are drawn without.
pub fn text_stroke(scale: f32) -> f32 {
    let device = if scale < 1.25 { 0.5 } else { 0.375 };
    device / scale.max(0.5)
}

/// The window's scale, for the frame and for the kit's borders
/// (`Theme.hairline`: one device pixel at 125% and 150%, as Chromium draws a
/// 1 px border).
fn set_scale(ui: &ScribeWindow) {
    let scale = ui.window().scale_factor();
    ui.set_device_scale(scale);
    ui.global::<Theme>().set_device_scale(scale);
}

fn set_text_stroke(ui: &ScribeWindow) {
    if on_winit() && cfg!(windows) {
        ui.global::<Theme>()
            .set_text_stroke(text_stroke(ui.window().scale_factor()));
    }
}

fn icon(name: &str) -> IconName {
    match name {
        "gauge" => IconName::Gauge,
        "history" => IconName::History,
        "file-audio" => IconName::FileAudio,
        "mic" => IconName::Mic,
        "book-open" => IconName::BookOpen,
        "radio" => IconName::Radio,
        "clock" => IconName::Clock,
        "database" => IconName::Database,
        "keyboard" => IconName::Keyboard,
        "sparkles" => IconName::Sparkles,
        "cloud" => IconName::Cloud,
        "plug" => IconName::Plug,
        "chart" => IconName::Chart,
        "timeline" => IconName::Timeline,
        "shield-check" => IconName::ShieldCheck,
        "palette" => IconName::Palette,
        "sliders" => IconName::Sliders,
        "monitor-cog" => IconName::MonitorCog,
        "info" => IconName::Info,
        _ => IconName::None,
    }
}

/// The sidebar's groups as the window shows them: their headings in
/// capitals (`.nav-group-label { text-transform: uppercase }`).
fn nav_model(groups: Vec<nav::Group>) -> ModelRc<NavGroup> {
    let groups: Vec<NavGroup> = groups
        .into_iter()
        .map(|group| NavGroup {
            title: group.title.to_uppercase().into(),
            entries: ModelRc::new(VecModel::from(
                group
                    .pages
                    .into_iter()
                    .map(|page| NavEntry {
                        page: page.index() as i32,
                        label: page.label().into(),
                        icon: icon(page.icon()),
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    ModelRc::new(VecModel::from(groups))
}

/// What the Start button shows for the tray's status word.
pub fn dictation_of(status: &str) -> (Dictation, bool) {
    match status {
        "Recording" => (Dictation::Recording, false),
        // `canStartRecording`: only from these.
        "Idle" | "Ready" | "Error" => (Dictation::Idle, true),
        _ => (Dictation::Idle, false),
    }
}

/// A pop-up dialog a page asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dialog {
    pub title: String,
    pub message: String,
    pub confirm: String,
    /// Empty for an information dialog, which has only its confirm button.
    pub cancel: String,
    pub danger: bool,
    /// Opens on Cancel, so a stray Enter allows nothing; a `danger` dialog
    /// always does.
    pub start_on_cancel: bool,
    /// More that a `danger` dialog can do, as a check box; empty for none.
    pub option: String,
}

impl Dialog {
    fn spec(&self) -> DialogSpec {
        DialogSpec {
            title: self.title.as_str().into(),
            message: self.message.as_str().into(),
            confirm: self.confirm.as_str().into(),
            cancel: self.cancel.as_str().into(),
            danger: self.danger,
            start_on_cancel: self.start_on_cancel,
            busy: false,
            option: self.option.as_str().into(),
        }
    }
}

type Answer = Box<dyn FnOnce(bool)>;

/// What the History page runs on.
type HistorySource = (Arc<dyn HistoryEngine>, Arc<dyn ClipPlayer>);
/// What the Timeline runs on.
type TimelineSource = (Arc<dyn TimelineEngine>, Arc<dyn ClipPlayer>);
/// What the Microphone page runs on.
type MicrophoneSource = (Arc<dyn MicrophoneEngine>, Arc<dyn ClipPlayer>);

/// Where the window was when it closed, to open there again.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Remembered {
    /// Its restored rectangle on the screen (physical pixels).
    rect: crate::place::Rect,
    maximized: bool,
}

/// The main window, on the UI thread: the window while it is open, and
/// what it showed while it is closed.
pub struct MainWindow {
    inner: Rc<Inner>,
}

struct Inner {
    window: RefCell<Option<ScribeWindow>>,
    dev: bool,
    /// The sidebar also has the pages still being built
    /// ([`MainWindow::show_unfinished_pages`]).
    unfinished_pages: Cell<bool>,
    page: Cell<Page>,
    landed_on: RefCell<String>,
    hits: RefCell<Vec<&'static Entry>>,
    look: RefCell<Look>,
    // Written and read by the Windows placement only.
    #[cfg_attr(not(windows), allow(dead_code))]
    remembered: Cell<Option<Remembered>>,
    size: Size,
    /// The engine, once the host exists ([`MainWindow::attach`]).
    cell: RefCell<Option<CoreCell>>,
    state: Arc<ShellState>,
    quit: RefCell<Option<Rc<dyn Fn()>>>,
    answer: RefCell<Option<Answer>>,
    /// The last press on the title bar (when and where on the screen), to
    /// tell a double click from a drag.
    #[cfg_attr(not(windows), allow(dead_code))]
    title_press: Cell<Option<(std::time::Instant, (i32, i32))>>,
    /// `--frame-proof`: the request file, and the timer that reads it.
    requests: Option<PathBuf>,
    watch: slint::Timer,
    /// The update screens' state and the engine behind it, once the engine
    /// runs ([`MainWindow::start_updates`]); kept while the window is
    /// closed, so it opens on the screen that was showing.
    updates: RefCell<Option<UpdateScreens>>,
    /// A proof run's update engine, which its requests drive.
    fixture: RefCell<Option<Arc<FixtureEngine>>>,
    /// The History page's controller while the page is open in the window
    /// (`pages::history`); dropped when the page or the window closes.
    history: RefCell<Option<HistoryController>>,
    /// The same, for the engine's events, which arrive on other threads.
    history_events: Arc<Mutex<Option<WeakHistory>>>,
    /// A proof run's History engine and player, which its requests drive;
    /// kept while the page is closed, so a scene stays chosen.
    history_fixture: RefCell<Option<(Arc<FixtureHistory>, Arc<FixturePlayer>)>>,
    /// The real player, made once: it holds no device while nothing plays.
    player: RefCell<Option<Arc<SoundPlayer>>>,
    /// An engine and player a test gives the page instead.
    history_source: RefCell<Option<HistorySource>>,
    /// The time zone History shows dates in: the computer's, or a test's.
    history_zone: Cell<Zone>,
    /// The General page's controller while the page is open
    /// (`pages::general`), and the same for the engine's events.
    general: RefCell<Option<GeneralController>>,
    general_events: Arc<Mutex<Option<WeakGeneral>>>,
    /// An engine a test or a proof run gives the General page instead of
    /// the real one.
    general_source: RefCell<Option<Arc<dyn GeneralEngine>>>,
    /// The About page's controller while the page is open (`pages::about`),
    /// the engine a test or a proof run gives it, and the tab its next
    /// opening shows (the "What's new" line asks for Release notes).
    about: RefCell<Option<AboutController>>,
    about_source: RefCell<Option<Arc<dyn AboutEngine>>>,
    about_fixture: RefCell<Option<Arc<FixtureAbout>>>,
    about_tab: Cell<Option<AboutTab>>,
    /// The same for the Dictation page (`pages::dictation_page`), and a
    /// proof run's fixture engine, which its requests drive.
    dictation_page: RefCell<Option<DictationController>>,
    dictation_page_events: Arc<Mutex<Option<WeakDictation>>>,
    dictation_page_source: RefCell<Option<Arc<dyn DictationEngine>>>,
    dictation_page_fixture: RefCell<Option<Arc<FixtureDictation>>>,
    /// A proof run's General fixture, for its requests.
    general_fixture: RefCell<Option<Arc<FixtureGeneral>>>,
    /// The Words page's controller while the page is open (`pages::words`),
    /// and the same for the engine's events.
    words: RefCell<Option<WordsController>>,
    words_events: Arc<Mutex<Option<WeakWords>>>,
    /// An engine a test gives the Words page instead of the real one.
    words_source: RefCell<Option<Arc<dyn WordsEngine>>>,
    /// A proof run's Words engine, which its requests drive; kept while the
    /// page is closed, so a scene stays chosen.
    words_fixture: RefCell<Option<Arc<FixtureWords>>>,
    /// The window's one Words engine thread, which every opening of the page
    /// shares (so an earlier opening's saves land first), and a save refused
    /// after its page closed, for the next opening.
    words_worker: pages::words::WordsWorker,
    /// The same three for the Appearance page (`pages::appearance`), and a
    /// proof run's fixture engine, which its requests drive.
    appearance: RefCell<Option<AppearanceController>>,
    appearance_events: Arc<Mutex<Option<WeakAppearance>>>,
    appearance_source: RefCell<Option<Arc<dyn AppearanceEngine>>>,
    appearance_fixture: RefCell<Option<Arc<FixtureAppearance>>>,
    /// The same four for the GitHub backup page (`pages::github_backup`),
    /// and its GitHub work, which outlives the page (a sign-in or a backup
    /// goes on while the page is closed).
    github_backup: RefCell<Option<GitHubBackupController>>,
    github_backup_events: Arc<Mutex<Option<WeakGitHubBackup>>>,
    github_backup_source: RefCell<Option<Arc<dyn GitHubBackupEngine>>>,
    github_backup_fixture: RefCell<Option<Arc<FixtureGitHubBackup>>>,
    github_backup_network: Arc<Network>,
    /// The deletes confirmed on History, Your data, the Timeline and
    /// Listening and the undos on Assistants, which go on when the page or
    /// the window closes and which the quit waits for.
    history_deletes: Outstanding,
    your_data_deletes: Outstanding,
    assistants_deletes: Outstanding,
    timeline_deletes: Outstanding,
    listening_deletes: Outstanding,
    github_backup_zone: Cell<Option<chrono::FixedOffset>>,
    /// The same four for the Models and language page (`pages::models`).
    models: RefCell<Option<ModelsController>>,
    models_events: Arc<Mutex<Option<WeakModels>>>,
    models_source: RefCell<Option<Arc<dyn ModelsEngine>>>,
    models_fixture: RefCell<Option<Arc<FixtureModels>>>,
    /// The same for the Home page (`pages::home`), and the time zone it
    /// shows dates in.
    home: RefCell<Option<HomeController>>,
    home_events: Arc<Mutex<Option<WeakHome>>>,
    home_source: RefCell<Option<Arc<dyn HomeEngine>>>,
    home_fixture: RefCell<Option<Arc<FixtureHome>>>,
    home_zone: Cell<Zone>,
    /// The Transcribe a file page's controller, made when the page first
    /// opens and kept while the shell runs (a transcription outlives the
    /// page and the window), whether the page is drawn now, an engine a
    /// test gives it, and a proof run's fixture engine.
    transcribe: RefCell<Option<TranscribeController>>,
    transcribe_shown: Cell<bool>,
    transcribe_source: RefCell<Option<Arc<dyn TranscribeEngine>>>,
    transcribe_fixture: RefCell<Option<Arc<FixtureTranscribe>>>,
    /// The same four for the Hotkeys page (`pages::hotkeys`).
    hotkeys: RefCell<Option<HotkeysController>>,
    hotkeys_events: Arc<Mutex<Option<WeakHotkeys>>>,
    hotkeys_source: RefCell<Option<Arc<dyn HotkeysEngine>>>,
    hotkeys_fixture: RefCell<Option<Arc<FixtureHotkeys>>>,
    /// The same three for the Your data page (`pages::your_data`), and a
    /// proof run's fixture engine for it, which its requests drive.
    your_data: RefCell<Option<YourDataController>>,
    your_data_events: Arc<Mutex<Option<WeakYourData>>>,
    your_data_source: RefCell<Option<Arc<dyn YourDataEngine>>>,
    your_data_fixture: RefCell<Option<Arc<FixtureYourData>>>,
    /// The same four for the Assistants page (`pages::assistants`), and the
    /// time zone it shows times in.
    assistants: RefCell<Option<AssistantsController>>,
    assistants_events: Arc<Mutex<Option<WeakAssistants>>>,
    assistants_source: RefCell<Option<Arc<dyn AssistantsEngine>>>,
    assistants_fixture: RefCell<Option<Arc<FixtureAssistants>>>,
    assistants_zone: Cell<Zone>,
    /// The same for the Timeline (`pages::timeline`), which hears no engine
    /// event: the timer it looks for news with while it is open, and its
    /// notices, which outlive it.
    timeline: RefCell<Option<(TimelineController, slint::Timer)>>,
    timeline_source: RefCell<Option<TimelineSource>>,
    timeline_fixture: RefCell<Option<(Arc<FixtureTimeline>, Arc<FixturePlayer>)>>,
    timeline_zone: Cell<Zone>,
    timeline_notices: Arc<WindowNotices>,
    /// The same four for the Stats page (`pages::stats`).
    stats: RefCell<Option<StatsController>>,
    stats_events: Arc<Mutex<Option<WeakStats>>>,
    stats_source: RefCell<Option<Arc<dyn StatsEngine>>>,
    stats_fixture: RefCell<Option<Arc<FixtureStats>>>,
    /// The same for the Microphone page (`pages::microphone`), and a proof
    /// run's fixture engine, which its requests drive.
    microphone: RefCell<Option<MicrophoneController>>,
    microphone_events: Arc<Mutex<Option<WeakMicrophone>>>,
    microphone_source: RefCell<Option<MicrophoneSource>>,
    microphone_fixture: RefCell<Option<Arc<FixtureMicrophone>>>,
    /// The same four for the Listening page (`pages::listening`).
    listening: RefCell<Option<ListeningController>>,
    listening_events: Arc<Mutex<Option<WeakListening>>>,
    listening_source: RefCell<Option<Arc<dyn ListeningEngine>>>,
    listening_fixture: RefCell<Option<Arc<FixtureListening>>>,
    /// The Developer page's controller while the page is open
    /// (`pages::developer`), and the engine a test or a proof run gives it.
    /// It follows no engine event.
    developer: RefCell<Option<DeveloperController>>,
    developer_source: RefCell<Option<Arc<dyn DeveloperEngine>>>,
    developer_fixture: RefCell<Option<Arc<FixtureDeveloper>>>,
    /// The same three for the Local AI page (`pages::local_ai`), and what
    /// outlives one opening of it: its one settings thread, and a save
    /// refused after the page closed, shown when it opens next.
    local_ai: RefCell<Option<LocalAiController>>,
    local_ai_events: Arc<Mutex<Option<WeakLocalAi>>>,
    local_ai_source: RefCell<Option<Arc<dyn LocalAiEngine>>>,
    local_ai_kept: LocalAiKept,
    /// A proof run's Local AI fixture engine, which its requests drive.
    local_ai_fixture: RefCell<Option<Arc<FixtureLocalAi>>>,
    /// The open dialog keeps showing ("Working…") after its confirm until
    /// the page closes it ([`PageShell::confirm`]).
    dialog_waits: Cell<bool>,
    /// Which dialog opened last, so that a page's late answer closes only
    /// the dialog it was asked in.
    dialog_turn: Cell<u64>,
    dialog: RefCell<Dialog>,
    /// The notices (`toasts`), kept while the window is closed.
    toasts: Toasts,
}

thread_local! {
    /// Set while the main window's native window is being made, for the
    /// backend's window attributes hook (`select_backend`).
    static CREATING_FRAME: Cell<bool> = const { Cell::new(false) };
    /// The window, for calls that arrive from other threads through the
    /// event loop ([`FramePort`]).
    static FRAME: RefCell<Option<Rc<Inner>>> = const { RefCell::new(None) };
}

fn with_frame(run: impl FnOnce(&Rc<Inner>)) {
    FRAME.with(|frame| {
        if let Some(inner) = frame.borrow().as_ref() {
            run(inner);
        }
    });
}

impl MainWindow {
    /// The window of a Dev or a stable build, following `state`. With
    /// `proof_folder` (`--frame-proof`) it reads requests from
    /// [`REQUEST_FILE`] in that folder.
    pub fn new(dev: bool, state: Arc<ShellState>, proof_folder: Option<PathBuf>) -> Self {
        let history_deletes = Outstanding::default();
        let inner = Rc::new(Inner {
            window: RefCell::new(None),
            dev,
            unfinished_pages: Cell::new(false),
            page: Cell::new(Page::Home),
            landed_on: RefCell::default(),
            hits: RefCell::default(),
            look: RefCell::default(),
            remembered: Cell::new(None),
            size: Arc::default(),
            cell: RefCell::new(None),
            state: state.clone(),
            quit: RefCell::new(None),
            answer: RefCell::new(None),
            title_press: Cell::new(None),
            requests: proof_folder.map(|folder| folder.join(REQUEST_FILE)),
            watch: slint::Timer::default(),
            updates: RefCell::new(None),
            fixture: RefCell::new(None),
            history: RefCell::new(None),
            history_events: Arc::default(),
            history_fixture: RefCell::new(None),
            player: RefCell::new(None),
            history_source: RefCell::new(None),
            history_zone: Cell::new(Zone::Local),
            general: RefCell::new(None),
            general_events: Arc::default(),
            general_source: RefCell::new(None),
            about: RefCell::new(None),
            about_source: RefCell::new(None),
            about_fixture: RefCell::new(None),
            about_tab: Cell::new(None),
            dictation_page: RefCell::new(None),
            dictation_page_events: Arc::default(),
            dictation_page_source: RefCell::new(None),
            dictation_page_fixture: RefCell::new(None),
            general_fixture: RefCell::new(None),
            words: RefCell::new(None),
            words_events: Arc::default(),
            words_source: RefCell::new(None),
            words_fixture: RefCell::new(None),
            words_worker: Default::default(),
            appearance: RefCell::new(None),
            appearance_events: Arc::default(),
            appearance_source: RefCell::new(None),
            appearance_fixture: RefCell::new(None),
            github_backup: RefCell::new(None),
            github_backup_events: Arc::default(),
            github_backup_source: RefCell::new(None),
            github_backup_fixture: RefCell::new(None),
            github_backup_network: Network::new(),
            your_data_deletes: Outstanding::telling(&history_deletes),
            assistants_deletes: Outstanding::telling(&history_deletes),
            timeline_deletes: Outstanding::telling(&history_deletes),
            listening_deletes: Outstanding::telling(&history_deletes),
            history_deletes,
            github_backup_zone: Cell::new(None),
            models: RefCell::new(None),
            models_events: Arc::default(),
            models_source: RefCell::new(None),
            models_fixture: RefCell::new(None),
            home: RefCell::new(None),
            home_events: Arc::default(),
            home_source: RefCell::new(None),
            home_fixture: RefCell::new(None),
            home_zone: Cell::new(Zone::Local),
            transcribe: RefCell::new(None),
            transcribe_shown: Cell::new(false),
            transcribe_source: RefCell::new(None),
            transcribe_fixture: RefCell::new(None),
            hotkeys: RefCell::new(None),
            hotkeys_events: Arc::default(),
            hotkeys_source: RefCell::new(None),
            hotkeys_fixture: RefCell::new(None),
            your_data: RefCell::new(None),
            your_data_events: Arc::default(),
            your_data_source: RefCell::new(None),
            your_data_fixture: RefCell::new(None),
            assistants: RefCell::new(None),
            assistants_events: Arc::default(),
            assistants_source: RefCell::new(None),
            assistants_fixture: RefCell::new(None),
            assistants_zone: Cell::new(Zone::Local),
            timeline: RefCell::new(None),
            timeline_source: RefCell::new(None),
            timeline_fixture: RefCell::new(None),
            timeline_zone: Cell::new(Zone::Local),
            timeline_notices: Arc::new(WindowNotices::new(|| {
                let _ = slint::invoke_from_event_loop(|| {
                    with_frame(|inner| inner.show_timeline_notices());
                });
            })),
            stats: RefCell::new(None),
            stats_events: Arc::default(),
            stats_source: RefCell::new(None),
            stats_fixture: RefCell::new(None),
            microphone: RefCell::new(None),
            microphone_events: Arc::default(),
            microphone_source: RefCell::new(None),
            microphone_fixture: RefCell::new(None),
            listening: RefCell::new(None),
            listening_events: Arc::default(),
            listening_source: RefCell::new(None),
            listening_fixture: RefCell::new(None),
            developer: RefCell::new(None),
            developer_source: RefCell::new(None),
            developer_fixture: RefCell::new(None),
            local_ai: RefCell::new(None),
            local_ai_events: Arc::default(),
            local_ai_source: RefCell::new(None),
            local_ai_kept: LocalAiKept::new(),
            local_ai_fixture: RefCell::new(None),
            dialog_waits: Cell::new(false),
            dialog_turn: Cell::new(0),
            dialog: RefCell::default(),
            toasts: Toasts::new(&state),
        });
        FRAME.with(|frame| *frame.borrow_mut() = Some(inner.clone()));
        // The History page follows the engine's events while it is open.
        let history = inner.history_events.clone();
        state.on_event(move |event| {
            let open = history
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakHistory::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does General.
        let general = inner.general_events.clone();
        state.on_event(move |event| {
            let open = general
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakGeneral::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Words.
        let words = inner.words_events.clone();
        state.on_event(move |event| {
            let open = words
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakWords::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Appearance.
        let appearance = inner.appearance_events.clone();
        state.on_event(move |event| {
            let open = appearance
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakAppearance::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Models and language (a download's progress among them).
        let models = inner.models_events.clone();
        state.on_event(move |event| {
            let open = models
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakModels::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Hotkeys.
        let hotkeys = inner.hotkeys_events.clone();
        state.on_event(move |event| {
            let open = hotkeys
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakHotkeys::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // And Dictation.
        let dictation_page = inner.dictation_page_events.clone();
        state.on_event(move |event| {
            let open = dictation_page
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakDictation::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Home.
        let home = inner.home_events.clone();
        state.on_event(move |event| {
            let open = home
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakHome::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does GitHub backup.
        let github_backup = inner.github_backup_events.clone();
        state.on_event(move |event| {
            let open = github_backup
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakGitHubBackup::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Your data.
        let your_data = inner.your_data_events.clone();
        state.on_event(move |event| {
            let open = your_data
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakYourData::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Assistants.
        let assistants = inner.assistants_events.clone();
        state.on_event(move |event| {
            let open = assistants
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakAssistants::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Stats.
        let stats = inner.stats_events.clone();
        state.on_event(move |event| {
            let open = stats
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakStats::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // And Microphone.
        let microphone = inner.microphone_events.clone();
        state.on_event(move |event| {
            let open = microphone
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakMicrophone::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // And Listening.
        let listening = inner.listening_events.clone();
        state.on_event(move |event| {
            let open = listening
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakListening::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // So does Local AI.
        let local_ai = inner.local_ai_events.clone();
        state.on_event(move |event| {
            let open = local_ai
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .and_then(WeakLocalAi::upgrade);
            if let Some(page) = open {
                page.on_event(event);
            }
        });
        // The settings and the dictation state arrive on engine threads and
        // are written into the window on the UI thread.
        state.on_event(|event| {
            if let CoreEvent::SettingsChanged(settings) = event {
                let look = Look::from_settings(settings);
                let _ = slint::invoke_from_event_loop(move || {
                    with_frame(|inner| inner.set_look(look));
                });
            }
        });
        state.on_change(|| {
            let _ = slint::invoke_from_event_loop(|| with_frame(|inner| inner.show_status()));
        });
        if inner.requests.is_some() {
            let weak = Rc::downgrade(&inner);
            inner.watch.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(200),
                move || {
                    if let Some(inner) = weak.upgrade() {
                        inner.read_requests();
                    }
                },
            );
        }
        Self { inner }
    }

    /// The sidebar also has the pages still being built, from the window's
    /// next opening on: a test copy started with `--unfinished-pages`
    /// (`ThisCopy::unfinished_pages`). Without this call nothing opens one.
    pub fn show_unfinished_pages(&self) {
        self.inner.unfinished_pages.set(true);
    }

    /// The window as the host reaches it from any thread.
    pub fn port(&self) -> FramePort {
        FramePort {
            size: self.inner.size.clone(),
        }
    }

    /// The engine the window reads the settings from and starts dictations
    /// on, found through `cell` once it runs.
    pub fn attach(&self, cell: CoreCell) {
        self.inner
            .toasts
            .use_engine(Arc::new(CoreToasts(cell.clone())));
        *self.inner.cell.borrow_mut() = Some(cell);
    }

    /// The window's notices.
    pub fn toasts(&self) -> Toasts {
        self.inner.toasts.clone()
    }

    /// Starts the update screens on the running engine: the real one, or
    /// for a proof run (`--frame-proof`) a [`FixtureEngine`] that the
    /// requests drive and that writes what it hears to
    /// [`UPDATE_CALLS_FILE`]. What they start from (the switches, a pending
    /// "What's new" card) is read off the interface thread. `installs` is
    /// `--updates`: without it the real engine refuses Install
    /// ([`CoreUpdates::new`]).
    pub fn start_updates(&self, core: scribe_core::core::Core, installs: bool) {
        let engine: Arc<dyn UpdateEngine> = match &self.inner.requests {
            Some(requests) => {
                let fixture = Arc::new(FixtureEngine::new(Some(
                    requests.with_file_name(UPDATE_CALLS_FILE),
                )));
                *self.inner.fixture.borrow_mut() = Some(fixture.clone());
                fixture
            }
            None => Arc::new(CoreUpdates::new(core, installs)),
        };
        let screens = UpdateScreens::new(engine);
        self.attach_updates(screens.clone());
        let spawned = std::thread::Builder::new()
            .name("update-screens".into())
            .spawn(move || screens.load());
        if let Err(error) = spawned {
            log::warn!("The update screens' state could not be read: {error}");
        }
    }

    /// Shows `screens` in the window's update slots from now on, follows
    /// the engine's update events, and sends the slots' buttons to them.
    /// [`Self::start_updates`] calls it; a test gives its own engine.
    pub fn attach_updates(&self, screens: UpdateScreens) {
        screens.on_change(|| {
            // On the interface thread (a button) at once; from an engine
            // thread through the event loop.
            if FRAME.with(|frame| frame.borrow().is_some()) {
                with_frame(|inner| inner.show_updates());
            } else {
                let _ = slint::invoke_from_event_loop(|| with_frame(|inner| inner.show_updates()));
            }
        });
        let events = screens.clone();
        self.inner
            .state
            .on_event(move |event| events.on_event(event));
        *self.inner.updates.borrow_mut() = Some(screens);
        self.inner.show_updates();
    }

    /// The update screens' state, once they started.
    pub fn updates(&self) -> Option<UpdateScreens> {
        self.inner.updates.borrow().clone()
    }

    /// What ends the shell, for a close with "Minimize to tray" off.
    pub fn on_quit(&self, quit: impl Fn() + 'static) {
        *self.inner.quit.borrow_mut() = Some(Rc::new(quit));
    }

    /// Reads the settings again (once the engine runs).
    pub fn refresh_settings(&self) {
        self.inner.refresh_settings();
    }

    /// Takes the frame's settings from `settings` (as a settings change
    /// does), on the UI thread.
    pub fn apply_settings(&self, settings: &AppSettings) {
        self.inner.toasts.set_settings(settings);
        self.inner.set_look(Look::from_settings(settings));
    }

    /// Opens the window without taking the focus: the shell's own start.
    pub fn open_without_focus(&self) -> Result<(), slint::PlatformError> {
        self.inner.open(false, None)
    }

    /// Opens the window in front, with the focus: the user asked for it.
    pub fn open(&self, page: Option<Page>) -> Result<(), slint::PlatformError> {
        self.inner.open(true, page)
    }

    pub fn is_open(&self) -> bool {
        self.inner.window.borrow().is_some()
    }

    /// The open window, for tests.
    pub fn window(&self) -> Option<ScribeWindow> {
        self.inner
            .window
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// The page the window shows (or will show when it opens).
    pub fn page(&self) -> Page {
        self.inner.page.get()
    }

    /// Shows `page` (the sidebar's, the search's or a route's).
    pub fn navigate(&self, page: Page) {
        self.inner.navigate(page);
    }

    /// Asks the user in a pop-up dialog; `answered` hears true for confirm.
    /// Refused (false at once) while the window is closed.
    pub fn ask(&self, dialog: &Dialog, answered: impl FnOnce(bool) + 'static) {
        self.inner.ask(dialog, Box::new(answered));
    }

    /// The close the title bar's button, Alt+F4 and Windows ask for: to the
    /// tray, or the end of the shell when "Minimize to tray" is off.
    pub fn close(&self) {
        self.inner.close_requested();
    }

    /// The History page runs on `engine` and `player` from its next
    /// opening on (a test's), instead of the real engine.
    pub fn use_history(&self, engine: Arc<dyn HistoryEngine>, player: Arc<dyn ClipPlayer>) {
        *self.inner.history_source.borrow_mut() = Some((engine, player));
    }

    /// History shows its dates in `zone` from its next opening on (golden
    /// pictures that are the same on every machine).
    pub fn set_history_zone(&self, zone: Zone) {
        self.inner.history_zone.set(zone);
    }

    /// The History page's controller while the page is open.
    pub fn history(&self) -> Option<HistoryController> {
        self.inner.history.borrow().clone()
    }

    /// The General page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_general(&self, engine: Arc<dyn GeneralEngine>) {
        *self.inner.general_source.borrow_mut() = Some(engine);
    }

    /// The General page's controller while the page is open.
    pub fn general(&self) -> Option<GeneralController> {
        self.inner.general.borrow().clone()
    }

    /// The About page runs on `engine` from its next opening on (a test's),
    /// instead of the real engine.
    pub fn use_about(&self, engine: Arc<dyn AboutEngine>) {
        *self.inner.about_source.borrow_mut() = Some(engine);
    }

    /// The About page's controller while the page is open.
    pub fn about(&self) -> Option<AboutController> {
        self.inner.about.borrow().clone()
    }

    /// What a proof run's `focus-report` request writes: the open page and
    /// Slint's own focused element (see [`FOCUS_REPORT_FILE`]).
    pub fn focus_report(&self) -> String {
        match self.inner.window.borrow().as_ref() {
            Some(ui) => focus_report(ui, self.inner.page.get()),
            None => "window: none".to_string(),
        }
    }

    /// The Words page runs on `engine` from its next opening on (a test's),
    /// instead of the real engine.
    pub fn use_words(&self, engine: Arc<dyn WordsEngine>) {
        *self.inner.words_source.borrow_mut() = Some(engine);
    }

    /// The Words page's controller while the page is open.
    pub fn words(&self) -> Option<WordsController> {
        self.inner.words.borrow().clone()
    }

    /// Opens Words at its Suggestions card.
    pub fn review_suggestions(&self) {
        self.inner.review_suggestions();
    }

    /// The Appearance page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_appearance(&self, engine: Arc<dyn AppearanceEngine>) {
        *self.inner.appearance_source.borrow_mut() = Some(engine);
    }

    /// The Appearance page's controller while the page is open.
    pub fn appearance(&self) -> Option<AppearanceController> {
        self.inner.appearance.borrow().clone()
    }

    /// The GitHub backup page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_github_backup(&self, engine: Arc<dyn GitHubBackupEngine>) {
        *self.inner.github_backup_source.borrow_mut() = Some(engine);
    }

    /// The GitHub backup page shows times in `zone` from its next opening
    /// on, instead of the system's (tests and pictures).
    pub fn set_github_backup_zone(&self, zone: chrono::FixedOffset) {
        self.inner.github_backup_zone.set(Some(zone));
    }

    /// The GitHub backup page's controller while the page is open.
    pub fn github_backup(&self) -> Option<GitHubBackupController> {
        self.inner.github_backup.borrow().clone()
    }

    /// The GitHub backup page's work, which goes on while the page is
    /// closed.
    pub fn github_backup_network(&self) -> Arc<Network> {
        self.inner.github_backup_network.clone()
    }

    /// The shell is quitting: the window is hidden and destroyed now (its
    /// pages dropped, a GitHub sign-in waiting for the user canceled), so
    /// nothing stays on screen, answering no messages, while the quit waits
    /// and the engine stops. Returns what the quit waits for before the
    /// engine stops (`EngineShutdown::run_after`): the GitHub backup page's
    /// work, and the deletes confirmed on History, Your data, the Timeline
    /// and Listening and the undos on Assistants, which outlive the page and
    /// the window. Nobody can press Undo any more, so every offer of it ends
    /// here, and what waited for that end happens.
    pub fn close_for_quit(&self) -> Arc<dyn crate::shutdown::QuitWait> {
        self.inner.destroy();
        self.inner.timeline_notices.end();
        for toast in self.inner.toasts.toasts() {
            if toast.notice.action == Some(Action::Undo) {
                self.inner.toasts.dismiss(toast.id);
            }
        }
        let deletes = (
            Arc::new(self.inner.history_deletes.clone()),
            (
                Arc::new(self.inner.your_data_deletes.clone()),
                (
                    Arc::new(self.inner.assistants_deletes.clone()),
                    (
                        Arc::new(self.inner.timeline_deletes.clone()),
                        self.inner.listening_deletes.clone(),
                    ),
                ),
            ),
        );
        Arc::new((self.inner.github_backup_network.clone(), deletes))
    }

    /// The Models and language page runs on `engine` from its next opening
    /// on (a test's), instead of the real engine.
    pub fn use_models(&self, engine: Arc<dyn ModelsEngine>) {
        *self.inner.models_source.borrow_mut() = Some(engine);
    }

    /// The Models and language page's controller while the page is open.
    pub fn models(&self) -> Option<ModelsController> {
        self.inner.models.borrow().clone()
    }

    /// The Transcribe a file page runs on `engine` from its first opening
    /// on (a test's), instead of the real engine.
    pub fn use_transcribe(&self, engine: Arc<dyn TranscribeEngine>) {
        *self.inner.transcribe_source.borrow_mut() = Some(engine);
    }

    /// The Transcribe a file page's controller, once the page has opened.
    pub fn transcribe(&self) -> Option<TranscribeController> {
        self.inner.transcribe.borrow().clone()
    }

    /// Files dragged over the window, as winit says it on Windows (Slint's
    /// test platform has no drags of its own).
    pub fn file_drag(&self, drag: FileDrag) {
        self.inner.file_drag(drag);
    }

    /// The Microphone page runs on `engine` and `player` from its next
    /// opening on (a test's), instead of the real engine.
    pub fn use_microphone(&self, engine: Arc<dyn MicrophoneEngine>, player: Arc<dyn ClipPlayer>) {
        *self.inner.microphone_source.borrow_mut() = Some((engine, player));
    }

    /// The Microphone page's controller while the page is open.
    pub fn microphone(&self) -> Option<MicrophoneController> {
        self.inner.microphone.borrow().clone()
    }

    /// The Listening page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_listening(&self, engine: Arc<dyn ListeningEngine>) {
        *self.inner.listening_source.borrow_mut() = Some(engine);
    }

    /// The Listening page's controller while the page is open.
    pub fn listening(&self) -> Option<ListeningController> {
        self.inner.listening.borrow().clone()
    }

    /// The Hotkeys page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_hotkeys(&self, engine: Arc<dyn HotkeysEngine>) {
        *self.inner.hotkeys_source.borrow_mut() = Some(engine);
    }

    /// The Hotkeys page's controller while the page is open.
    pub fn hotkeys(&self) -> Option<HotkeysController> {
        self.inner.hotkeys.borrow().clone()
    }

    /// The Dictation page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_dictation_page(&self, engine: Arc<dyn DictationEngine>) {
        *self.inner.dictation_page_source.borrow_mut() = Some(engine);
    }

    /// The Dictation page's controller while the page is open.
    pub fn dictation_page(&self) -> Option<DictationController> {
        self.inner.dictation_page.borrow().clone()
    }

    /// The Home page runs on `engine` from its next opening on (a test's),
    /// instead of the real engine.
    pub fn use_home(&self, engine: Arc<dyn HomeEngine>) {
        *self.inner.home_source.borrow_mut() = Some(engine);
    }

    /// Home shows its dates in `zone` from its next opening on.
    pub fn set_home_zone(&self, zone: Zone) {
        self.inner.home_zone.set(zone);
    }

    /// The Home page's controller while the page is open.
    pub fn home(&self) -> Option<HomeController> {
        self.inner.home.borrow().clone()
    }

    /// The Your data page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_your_data(&self, engine: Arc<dyn YourDataEngine>) {
        *self.inner.your_data_source.borrow_mut() = Some(engine);
    }

    /// The Your data page's controller while the page is open.
    pub fn your_data(&self) -> Option<YourDataController> {
        self.inner.your_data.borrow().clone()
    }

    /// The Assistants page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_assistants(&self, engine: Arc<dyn AssistantsEngine>) {
        *self.inner.assistants_source.borrow_mut() = Some(engine);
    }

    /// Assistants shows its times in `zone` from its next opening on.
    pub fn set_assistants_zone(&self, zone: Zone) {
        self.inner.assistants_zone.set(zone);
    }

    /// The Assistants page's controller while the page is open.
    pub fn assistants(&self) -> Option<AssistantsController> {
        self.inner.assistants.borrow().clone()
    }

    /// The Timeline runs on `engine` and `player` from its next opening on
    /// (a test's), instead of the real engine.
    pub fn use_timeline(&self, engine: Arc<dyn TimelineEngine>, player: Arc<dyn ClipPlayer>) {
        *self.inner.timeline_source.borrow_mut() = Some((engine, player));
    }

    /// The Timeline shows its times in `zone` from its next opening on.
    pub fn set_timeline_zone(&self, zone: Zone) {
        self.inner.timeline_zone.set(zone);
    }

    /// The Timeline's controller while the page is open.
    pub fn timeline(&self) -> Option<TimelineController> {
        self.inner.timeline()
    }

    /// Shows what the Timeline has to say, which waits for the event loop.
    pub fn show_timeline_notices(&self) {
        self.inner.show_timeline_notices();
    }

    /// Opens the Timeline with the question "Delete the last 10 minutes?",
    /// counted back from `asked`: for the key and the tray
    /// (`scribe_core::ambient::pages::DELETE_LAST_ROUTE`). While users have
    /// no Timeline (`nav::unfinished`) it does nothing and says so with
    /// false.
    pub fn ask_delete_last_minutes(&self, asked: chrono::DateTime<chrono::Utc>) -> bool {
        self.inner.ask_delete_last_minutes(asked)
    }

    /// Opens the window in front, with the focus, where `way` leads: what the
    /// tray and the keys do ([`FramePort`]).
    pub fn go(&self, way: Way) -> Result<(), slint::PlatformError> {
        self.inner.go(way)
    }

    /// The Stats page runs on `engine` from its next opening on (a test's),
    /// instead of the real engine.
    pub fn use_stats(&self, engine: Arc<dyn StatsEngine>) {
        *self.inner.stats_source.borrow_mut() = Some(engine);
    }

    /// The Stats page's controller while the page is open.
    pub fn stats(&self) -> Option<StatsController> {
        self.inner.stats.borrow().clone()
    }

    /// The Developer page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_developer(&self, engine: Arc<dyn DeveloperEngine>) {
        *self.inner.developer_source.borrow_mut() = Some(engine);
    }

    /// The Developer page's controller while the page is open.
    pub fn developer(&self) -> Option<DeveloperController> {
        self.inner.developer.borrow().clone()
    }

    /// The Local AI page runs on `engine` from its next opening on (a
    /// test's), instead of the real engine.
    pub fn use_local_ai(&self, engine: Arc<dyn LocalAiEngine>) {
        *self.inner.local_ai_source.borrow_mut() = Some(engine);
    }

    /// The Local AI page's controller while the page is open.
    pub fn local_ai(&self) -> Option<LocalAiController> {
        self.inner.local_ai.borrow().clone()
    }

    /// Whether the Local AI page's settings thread runs: from the page's
    /// first opening until it is gone and its saves have run (tests).
    #[doc(hidden)]
    pub fn local_ai_thread_running(&self) -> bool {
        self.inner.local_ai_kept.running()
    }
}

impl Inner {
    fn core(&self) -> Option<scribe_core::core::Core> {
        self.cell.borrow().as_ref()?.get()
    }

    fn core_settings(&self) -> Option<AppSettings> {
        let core = self.core()?;
        match core.backend().db().and_then(|db| db.get_settings()) {
            Ok(settings) => Some(settings),
            Err(error) => {
                log::warn!("The window could not read the settings. {}", error.message);
                None
            }
        }
    }

    fn refresh_settings(&self) {
        if let Some(settings) = self.core_settings() {
            self.toasts.set_settings(&settings);
            self.set_look(Look::from_settings(&settings));
        }
    }

    /// The sidebar's groups in this copy.
    fn groups(&self) -> ModelRc<NavGroup> {
        let developer = self.look.borrow().developer;
        nav_model(if self.unfinished_pages.get() {
            nav::groups_with_unfinished(developer)
        } else {
            nav::groups(developer)
        })
    }

    /// Whether this copy's sidebar has `page`; no other page opens.
    fn in_sidebar(&self, page: Page) -> bool {
        nav::shown(page, self.look.borrow().developer)
            || (self.unfinished_pages.get() && nav::unfinished(page))
    }

    fn set_look(&self, look: Look) {
        let developer_changed = self.look.borrow().developer != look.developer;
        *self.look.borrow_mut() = look;
        let look = self.look.borrow().clone();
        // Developer turned off while its page is open: back to Home, as
        // today.
        if !self.in_sidebar(self.page.get()) {
            self.page.set(Page::Home);
        }
        if let Some(ui) = self.window.borrow().as_ref() {
            apply_look(ui, &look);
            if developer_changed {
                ui.set_groups(self.groups());
            }
            self.show_page(ui);
        }
    }

    fn show_status(&self) {
        if let Some(ui) = self.window.borrow().as_ref() {
            let (dictation, can_start) = dictation_of(&self.state.view().status);
            ui.set_dictation(dictation);
            ui.set_can_start(can_start);
        }
    }

    /// The update slots of the open window show the update screens' state.
    fn show_updates(&self) {
        if let Some(ui) = self.window.borrow().as_ref() {
            self.show_updates_on(ui);
        }
    }

    fn show_updates_on(&self, ui: &ScribeWindow) {
        if let Some(screens) = self.updates.borrow().as_ref() {
            update_view::show_in_frame(ui, &screens.model());
        }
    }

    /// The window came to the front: the engine checks for updates, as
    /// today's window does on its `focus` event (the engine honors
    /// "Automatically check for updates").
    fn focus_check(&self) {
        if let Some(screens) = self.updates.borrow().as_ref() {
            screens.focus_check();
        }
        // Words reads replacements.txt again, as today's page does on focus.
        if let Some(words) = self.words.borrow().as_ref() {
            words.refresh_replacements();
        }
        // "Last used" can change without an event, and nothing polls it.
        if let Some(assistants) = self.assistants.borrow().as_ref() {
            assistants.refresh();
        }
        if let Some(timeline) = self.timeline() {
            timeline.refresh();
        }
        // Devices come and go without an event.
        if let Some(listening) = self.listening.borrow().as_ref() {
            listening.refresh();
        }
        // It may be another day than the one the page was read on.
        if let Some(stats) = self.stats.borrow().as_ref() {
            stats.refresh();
        }
    }

    /// The window came to the front: "Launch at startup" follows a change
    /// made in Windows' Startup apps list meanwhile, as today's window does
    /// on focus (the installed copy only; `tray_menu::follow_windows_switch`).
    fn follow_startup_switch(&self) {
        crate::tray_menu::follow_windows_switch(self.core(), self.state.sign_in_allowed());
    }

    fn show_page(&self, ui: &ScribeWindow) {
        let page = self.page.get();
        ui.set_page(page.index() as i32);
        ui.set_page_title(page.label().into());
        ui.set_landed_on(self.landed_on.borrow().as_str().into());
        ui.set_page_kind(pages::kind(page));
        self.sync_pages(ui);
    }

    /// The open page's controller exists while the page shows, and only
    /// then: built when History opens (a fresh view, as today's page
    /// mounts), dropped when another page opens or the window closes.
    fn sync_pages(&self, ui: &ScribeWindow) {
        self.sync_general(ui);
        self.sync_about(ui);
        self.sync_words(ui);
        self.sync_dictation_page(ui);
        self.sync_appearance(ui);
        self.sync_github_backup(ui);
        self.sync_models(ui);
        self.sync_home(ui);
        self.sync_transcribe(ui);
        self.sync_hotkeys(ui);
        self.sync_your_data(ui);
        self.sync_assistants(ui);
        self.sync_timeline(ui);
        self.sync_stats(ui);
        self.sync_microphone(ui);
        self.sync_listening(ui);
        self.sync_developer(ui);
        self.sync_local_ai(ui);
        let wanted = self.page.get() == Page::History;
        let open = self.history.borrow().is_some();
        if wanted && !open {
            let Some((engine, player)) = self.history_source() else {
                log::warn!("The History page has no engine yet");
                return;
            };
            let controller = HistoryController::keeping(
                engine,
                player,
                self.history_zone.get(),
                pages::history::DEBOUNCE,
                self.history_deletes.clone(),
            );
            pages::history::show::bind(ui, &controller, Rc::new(FramePageShell));
            *self
                .history_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.history.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_history();
        }
    }

    /// The same for General: built when it opens, dropped when it closes.
    fn sync_general(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::General;
        let open = self.general.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.general_engine() else {
                log::warn!("The General page has no engine yet");
                return;
            };
            let controller = GeneralController::new(engine);
            pages::general::show::bind(ui, &controller);
            *self
                .general_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.general.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_general();
        }
    }

    /// The same for About: built when it opens, on the tab asked for (App
    /// details unless the "What's new" line asked for Release notes),
    /// dropped when it closes.
    fn sync_about(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::About;
        let open = self.about.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.about_engine() else {
                // A tab asked for is for this opening only.
                self.about_tab.take();
                log::warn!("The About page has no engine yet");
                return;
            };
            let controller = AboutController::new(engine);
            controller.set_tab(self.about_tab.take().unwrap_or_default());
            let navigate: Rc<dyn Fn(Page)> =
                Rc::new(|page| with_frame(|inner| inner.navigate(page)));
            pages::about::show::bind(ui, &controller, navigate);
            *self.about.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_about();
            pages::about::show::unbind(ui);
        }
    }

    /// The same for Appearance.
    fn sync_appearance(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Appearance;
        let open = self.appearance.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.appearance_engine() else {
                log::warn!("The Appearance page has no engine yet");
                return;
            };
            let controller = AppearanceController::new(engine);
            pages::appearance::show::bind(ui, &controller);
            *self
                .appearance_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.appearance.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_appearance();
        }
    }

    /// The same for GitHub backup, on the window's [`Network`], so a
    /// sign-in or a backup that is running shows again when it reopens.
    fn sync_github_backup(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::GitHubBackup;
        let open = self.github_backup.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.github_backup_engine() else {
                log::warn!("The GitHub backup page has no engine yet");
                return;
            };
            let controller =
                GitHubBackupController::with_network(engine, self.github_backup_network.clone());
            controller.set_zone(self.github_backup_zone.get());
            pages::github_backup::show::bind(ui, &controller);
            *self
                .github_backup_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.github_backup.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_github_backup();
        }
    }

    /// The same for Models and language. A download it started goes on
    /// when it closes (`pages::models`).
    fn sync_models(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::ModelsLanguage;
        let open = self.models.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.models_engine() else {
                log::warn!("The Models and language page has no engine yet");
                return;
            };
            let dictating = pages::models::is_dictating(&self.state.view().status);
            let controller = ModelsController::new(engine, dictating);
            pages::models::show::bind(ui, &controller, Rc::new(FramePageShell));
            *self
                .models_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.models.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            pages::models::show::unbind(ui);
            self.drop_models();
        }
    }

    fn drop_models(&self) {
        self.models.borrow_mut().take();
        *self
            .models_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The same for Home. Its cards open pages through the window's
    /// navigation, after the click is handled.
    fn sync_home(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Home;
        let open = self.home.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.home_engine() else {
                log::warn!("The Home page has no engine yet");
                return;
            };
            let controller =
                HomeController::with(engine, self.home_zone.get(), pages::home::DEBOUNCE);
            let navigate: Rc<dyn Fn(Page)> =
                Rc::new(|page| with_frame(|inner| inner.navigate(page)));
            pages::home::show::bind(ui, &controller, navigate);
            *self
                .home_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.home.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_home();
        }
    }

    fn drop_home(&self) {
        pages::home::show::unbind();
        self.home.borrow_mut().take();
        *self
            .home_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The same for Microphone.
    fn sync_microphone(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Microphone;
        let open = self.microphone.borrow().is_some();
        if wanted && !open {
            let Some((engine, player)) = self.microphone_source() else {
                log::warn!("The Microphone page has no engine yet");
                return;
            };
            let controller = MicrophoneController::new(engine, player);
            pages::microphone::show::bind(ui, &controller);
            *self
                .microphone_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.microphone.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_microphone();
        }
    }

    /// The same for Listening.
    fn sync_listening(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Listening;
        let open = self.listening.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.listening_engine() else {
                log::warn!("The Listening page has no engine yet");
                return;
            };
            let controller = ListeningController::keeping(engine, self.listening_deletes.clone());
            pages::listening::show::bind(ui, &controller, Rc::new(FramePageShell));
            *self
                .listening_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.listening.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_listening();
        }
    }

    /// The Listening page closes: a room test ends, which closes the
    /// microphone, and the window keeps nothing of what was heard.
    fn drop_listening(&self) {
        let controller = self.listening.borrow_mut().take();
        if let Some(controller) = controller {
            controller.close();
        }
        *self
            .listening_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Ok(window) = self.window.try_borrow()
            && let Some(ui) = window.as_ref()
        {
            pages::listening::show::clear(ui);
        }
    }

    /// What the Listening page runs on: a test's engine, a proof run's
    /// fixture (no microphone, nothing real read, saved or deleted), or the
    /// real engine once it runs.
    fn listening_engine(&self) -> Option<Arc<dyn ListeningEngine>> {
        if let Some(engine) = self.listening_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.listening_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreListening(self.core()?)))
    }

    /// A proof run's Listening fixture, made on first use.
    fn listening_fixture(&self) -> Option<Arc<FixtureListening>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.listening_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    Arc::new(FixtureListening::new(Some(
                        requests.with_file_name(LISTENING_CALLS_FILE),
                    )))
                })
                .clone(),
        )
    }

    /// The Timeline's "Set up listening": the Listening page with its setup
    /// open.
    fn open_listening_setup(&self) {
        self.navigate(Page::Listening);
        if let Some(listening) = self.listening.borrow().as_ref() {
            listening.open_setup();
        }
    }

    /// The same for Developer.
    fn sync_developer(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Developer;
        let open = self.developer.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.developer_engine() else {
                log::warn!("The Developer page has no engine yet");
                return;
            };
            let controller = DeveloperController::new(engine);
            pages::developer::show::bind(ui, &controller);
            *self.developer.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.developer.borrow_mut().take();
        }
    }

    /// What the Developer page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed), or the real
    /// engine once it runs.
    fn developer_engine(&self) -> Option<Arc<dyn DeveloperEngine>> {
        if let Some(engine) = self.developer_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.developer_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreDeveloper(self.core()?)))
    }

    /// A proof run's Developer fixture, made once (by the page's first
    /// opening or the first `developer-*` request) and kept. It takes
    /// global hotkeys as this copy does (`--hotkeys`), until a
    /// `developer-hotkeys` request says otherwise.
    fn developer_fixture(&self) -> Option<Arc<FixtureDeveloper>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.developer_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    let made =
                        FixtureDeveloper::new(Some(requests.with_file_name(DEVELOPER_CALLS_FILE)));
                    made.set_hotkeys(
                        self.core()
                            .is_some_and(|core| core.host().hotkeys_enabled()),
                    );
                    Arc::new(made)
                })
                .clone(),
        )
    }

    /// The same for Hotkeys. Dropping it while a row records registers the
    /// hotkeys again (`pages::hotkeys`).
    fn sync_hotkeys(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Hotkeys;
        let open = self.hotkeys.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.hotkeys_engine() else {
                log::warn!("The Hotkeys page has no engine yet");
                return;
            };
            let controller = HotkeysController::new(engine);
            pages::hotkeys::show::bind(ui, &controller);
            *self
                .hotkeys_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.hotkeys.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_hotkeys();
        }
    }

    fn drop_hotkeys(&self) {
        self.hotkeys.borrow_mut().take();
        *self
            .hotkeys_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What Models and language runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed; it announces
    /// what the real engine does through the shell's state), or the real
    /// engine once it runs.
    fn models_engine(&self) -> Option<Arc<dyn ModelsEngine>> {
        if let Some(engine) = self.models_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.models_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreModels(self.core()?)))
    }

    /// A proof run's Models and language fixture, made once (by the page's
    /// first opening or the first `models-*` request) and kept.
    fn models_fixture(&self) -> Option<Arc<FixtureModels>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.models_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    let state = self.state.clone();
                    Arc::new(
                        FixtureModels::new(Some(requests.with_file_name(MODELS_CALLS_FILE)))
                            .with_emit(move |event| state.apply(event)),
                    )
                })
                .clone(),
        )
    }

    /// What the Home page runs on: a test's engine, a proof run's fixture
    /// (made once, kept while the page is closed), or the real engine once
    /// it runs.
    fn home_engine(&self) -> Option<Arc<dyn HomeEngine>> {
        if let Some(engine) = self.home_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(requests) = &self.requests {
            let fixture = Arc::new(FixtureHome::new(Some(
                requests.with_file_name(HOME_CALLS_FILE),
            )));
            *self.home_fixture.borrow_mut() = Some(fixture.clone());
            *self.home_source.borrow_mut() = Some(fixture.clone());
            return Some(fixture);
        }
        Some(Arc::new(CoreHome(self.core()?)))
    }

    /// What the Hotkeys page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed), or the real
    /// engine once it runs.
    fn hotkeys_engine(&self) -> Option<Arc<dyn HotkeysEngine>> {
        if let Some(engine) = self.hotkeys_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(requests) = &self.requests {
            let fixture = Arc::new(FixtureHotkeys::new(Some(
                requests.with_file_name(HOTKEYS_CALLS_FILE),
            )));
            *self.hotkeys_fixture.borrow_mut() = Some(fixture.clone());
            *self.hotkeys_source.borrow_mut() = Some(fixture.clone());
            return Some(fixture);
        }
        Some(Arc::new(CoreHotkeys(self.core()?)))
    }

    /// The same for Your data.
    fn sync_your_data(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::YourData;
        let open = self.your_data.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.your_data_engine() else {
                log::warn!("The Your data page has no engine yet");
                return;
            };
            let controller = YourDataController::keeping(engine, self.your_data_deletes.clone());
            pages::your_data::show::bind(ui, &controller, Rc::new(FramePageShell));
            *self
                .your_data_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.your_data.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_your_data();
        }
    }

    /// The same for Assistants.
    fn sync_assistants(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Assistants;
        let open = self.assistants.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.assistants_engine() else {
                log::warn!("The Assistants page has no engine yet");
                return;
            };
            let controller = AssistantsController::keeping(
                engine,
                self.assistants_zone.get(),
                self.assistants_deletes.clone(),
            );
            pages::assistants::show::bind(ui, &controller, Rc::new(FramePageShell));
            ui.global::<AssistantsData>()
                .on_review(|_| with_frame(|inner| inner.review_suggestions()));
            *self
                .assistants_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.assistants.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_assistants();
        }
    }

    /// Assistants closes: a key its dialog still had goes with it, and the
    /// window keeps nothing of what the page showed.
    fn drop_assistants(&self) {
        self.assistants.borrow_mut().take();
        *self
            .assistants_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Ok(window) = self.window.try_borrow()
            && let Some(ui) = window.as_ref()
        {
            pages::assistants::show::clear(ui);
        }
    }

    /// What the Assistants page runs on: a test's engine, a proof run's
    /// fixture (nothing real is added, copied or deleted), or the real
    /// engine once it runs.
    fn assistants_engine(&self) -> Option<Arc<dyn AssistantsEngine>> {
        if let Some(engine) = self.assistants_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.assistants_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreAssistants {
            core: self.core()?,
            copy: self.state.assistant_copy()?,
        }))
    }

    /// A proof run's Assistants fixture, made on first use.
    fn assistants_fixture(&self) -> Option<Arc<FixtureAssistants>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.assistants_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    Arc::new(FixtureAssistants::new(Some(
                        requests.with_file_name(ASSISTANTS_CALLS_FILE),
                    )))
                })
                .clone(),
        )
    }

    fn timeline(&self) -> Option<TimelineController> {
        let open = self.timeline.borrow();
        open.as_ref().map(|(controller, _)| controller.clone())
    }

    /// The same for the Timeline.
    fn sync_timeline(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Timeline;
        let open = self.timeline.borrow().is_some();
        if wanted && !open {
            let Some((engine, player)) = self.timeline_source() else {
                log::warn!("The Timeline has no engine yet");
                return;
            };
            let controller = TimelineController::keeping(
                engine,
                player,
                self.timeline_notices.clone(),
                self.timeline_zone.get(),
                self.timeline_deletes.clone(),
            );
            let news = pages::timeline::show::bind(
                ui,
                &controller,
                |tab| with_frame(|inner| inner.open_history(tab)),
                || with_frame(|inner| inner.open_listening_setup()),
            );
            *self.timeline.borrow_mut() = Some((controller.clone(), news));
            controller.start();
        } else if !wanted && open {
            self.drop_timeline();
        }
    }

    /// The Timeline closes: its sound stops, and the window keeps nothing of
    /// what was said.
    fn drop_timeline(&self) {
        let open = self.timeline.borrow_mut().take();
        if let Some((controller, _)) = open {
            controller.close();
        }
        if let Ok(window) = self.window.try_borrow()
            && let Some(ui) = window.as_ref()
        {
            pages::timeline::show::clear(ui);
        }
    }

    /// What the Timeline runs on: a test's engine, a proof run's fixture (no
    /// microphone, nothing real read or deleted, no sound), or the real
    /// engine once it runs.
    fn timeline_source(&self) -> Option<TimelineSource> {
        if let Some(source) = self.timeline_source.borrow().clone() {
            return Some(source);
        }
        if let Some((engine, player)) = self.timeline_fixture() {
            return Some((engine, player));
        }
        let core = self.core()?;
        let player = self
            .player
            .borrow_mut()
            .get_or_insert_with(|| Arc::new(SoundPlayer::default()))
            .clone();
        Some((Arc::new(CoreTimeline(core)), player))
    }

    /// A proof run's Timeline fixture, made on first use.
    fn timeline_fixture(&self) -> Option<(Arc<FixtureTimeline>, Arc<FixturePlayer>)> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.timeline_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    let journal = Some(requests.with_file_name(TIMELINE_CALLS_FILE));
                    self.timeline_zone
                        .set(Zone::Fixed(pages::timeline::model::hours_west(8)));
                    (
                        Arc::new(FixtureTimeline::new(journal.clone())),
                        Arc::new(FixturePlayer::new(journal, false)),
                    )
                })
                .clone(),
        )
    }

    fn show_timeline_notices(&self) {
        self.timeline_notices.show_in(&self.toasts);
    }

    fn go(self: &Rc<Self>, way: Way) -> Result<(), slint::PlatformError> {
        match way {
            Way::Page(page) => self.open(true, page)?,
            Way::DeleteLastMinutes { asked } => {
                self.open(true, Some(Page::Timeline))?;
                self.ask_delete_last_minutes(asked);
            }
            Way::SetUpListening => {
                self.open(true, Some(Page::Listening))?;
                self.open_listening_setup();
            }
        }
        Ok(())
    }

    fn ask_delete_last_minutes(&self, asked: chrono::DateTime<chrono::Utc>) -> bool {
        if !self.in_sidebar(Page::Timeline) {
            log::warn!("There is no Timeline page yet to ask about the last minutes");
            return false;
        }
        self.navigate(Page::Timeline);
        match self.timeline() {
            Some(timeline) => {
                timeline.ask_last_minutes(asked);
                true
            }
            None => false,
        }
    }

    /// Opens History at `tab`.
    fn open_history(&self, tab: Tab) {
        self.navigate(Page::History);
        if let Some(history) = self.history.borrow().as_ref() {
            history.set_tab(tab);
        }
    }

    /// The same for Stats.
    fn sync_stats(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Stats;
        let open = self.stats.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.stats_engine() else {
                log::warn!("The Stats page has no engine yet");
                return;
            };
            let controller = StatsController::new(engine);
            pages::stats::show::bind(ui, &controller);
            *self
                .stats_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.stats.borrow_mut() = Some(controller.clone());
            controller.refresh();
        } else if !wanted && open {
            self.drop_stats();
        }
    }

    /// Stats closes: the window keeps nothing of what the page showed.
    fn drop_stats(&self) {
        self.stats.borrow_mut().take();
        *self
            .stats_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Ok(window) = self.window.try_borrow()
            && let Some(ui) = window.as_ref()
        {
            pages::stats::show::clear(ui);
        }
    }

    /// What the Stats page runs on: a test's engine, a proof run's fixture
    /// (invented numbers), or the real engine once it runs.
    fn stats_engine(&self) -> Option<Arc<dyn StatsEngine>> {
        if let Some(engine) = self.stats_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.stats_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreStats(self.core()?)))
    }

    /// A proof run's Stats fixture, made on first use.
    fn stats_fixture(&self) -> Option<Arc<FixtureStats>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.stats_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    Arc::new(FixtureStats::new(Some(
                        requests.with_file_name(STATS_CALLS_FILE),
                    )))
                })
                .clone(),
        )
    }

    /// The same for Local AI.
    fn sync_local_ai(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::LocalAi;
        let open = self.local_ai.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.local_ai_engine() else {
                log::warn!("The Local AI page has no engine yet");
                return;
            };
            let controller = LocalAiController::keeping(engine, &self.local_ai_kept);
            pages::local_ai::show::bind(ui, &controller);
            *self
                .local_ai_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.local_ai.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_local_ai();
        }
    }

    /// Local AI closes: what was typed and not saved is saved first.
    fn drop_local_ai(&self) {
        let controller = self.local_ai.borrow_mut().take();
        if let Some(controller) = controller {
            controller.close();
        }
        *self
            .local_ai_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What the Local AI page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed; it never reaches
    /// a server or another app), or the real engine once it runs.
    fn local_ai_engine(&self) -> Option<Arc<dyn LocalAiEngine>> {
        if let Some(engine) = self.local_ai_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.local_ai_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreLocalAi(self.core()?)))
    }

    /// A proof run's Local AI fixture, made once (by the page's first
    /// opening or the first request that sets it up); `None` outside a
    /// proof run.
    fn local_ai_fixture(&self) -> Option<Arc<FixtureLocalAi>> {
        let requests = self.requests.as_ref()?;
        let fixture = self
            .local_ai_fixture
            .borrow_mut()
            .get_or_insert_with(|| {
                Arc::new(FixtureLocalAi::new(Some(
                    requests.with_file_name(LOCAL_AI_CALLS_FILE),
                )))
            })
            .clone();
        Some(fixture)
    }

    fn drop_pages(&self) {
        self.drop_history();
        self.drop_general();
        self.drop_about();
        self.drop_words();
        self.drop_dictation_page();
        self.drop_appearance();
        self.drop_github_backup();
        self.drop_models();
        self.drop_home();
        self.drop_hotkeys();
        self.drop_your_data();
        self.drop_assistants();
        self.drop_timeline();
        self.drop_stats();
        self.drop_local_ai();
        self.transcribe_shown.set(false);
        self.drop_microphone();
        self.drop_listening();
        self.developer.borrow_mut().take();
    }

    /// Transcribe a file: its controller is made when the page first opens
    /// and kept, so a transcription goes on and its text stays after the
    /// page or the window closes; each opening draws it again.
    fn sync_transcribe(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::TranscribeFile;
        if wanted && !self.transcribe_shown.get() {
            let existing = self.transcribe.borrow().clone();
            let controller = match existing {
                Some(controller) => controller,
                None => {
                    let Some(engine) = self.transcribe_engine() else {
                        log::warn!("The Transcribe a file page has no engine yet");
                        return;
                    };
                    let controller = TranscribeController::new(engine);
                    *self.transcribe.borrow_mut() = Some(controller.clone());
                    controller
                }
            };
            pages::transcribe::show::bind(ui, &controller);
            self.transcribe_shown.set(true);
        } else if !wanted {
            self.transcribe_shown.set(false);
        }
    }

    /// Files dragged over the window go to the Transcribe a file page, while
    /// it is open with nothing over it. The page takes only a drop it saw
    /// come in. A file that comes in or is let go while the page is covered
    /// or gone only ends the drag the page still remembers.
    fn file_drag(&self, mut drag: FileDrag) {
        if matches!(drag, FileDrag::Over(_) | FileDrag::Dropped(_)) {
            let covered = self.window.borrow().as_ref().is_none_or(|ui| {
                ui.get_dialog_open() || ui.global::<crate::ui::FrameSlots>().get_overlay_shown()
            });
            if covered || !self.transcribe_shown.get() {
                drag = FileDrag::Left;
            }
        }
        let page = self.transcribe.borrow().clone();
        if let Some(page) = page {
            page.drag(drag);
        }
    }

    /// What the Transcribe a file page runs on: a test's engine, a proof
    /// run's fixture, or the real engine once it runs.
    fn transcribe_engine(&self) -> Option<Arc<dyn TranscribeEngine>> {
        if let Some(engine) = self.transcribe_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(requests) = &self.requests {
            let fixture = self.transcribe_fixture_for(requests);
            return Some(fixture);
        }
        let cell = self.cell.borrow().clone()?;
        Some(Arc::new(CoreTranscribe::new(cell)))
    }

    /// A proof run's fixture engine, made once.
    fn transcribe_fixture_for(&self, requests: &std::path::Path) -> Arc<FixtureTranscribe> {
        self.transcribe_fixture
            .borrow_mut()
            .get_or_insert_with(|| {
                Arc::new(FixtureTranscribe::new(Some(
                    requests.with_file_name(TRANSCRIBE_CALLS_FILE),
                )))
            })
            .clone()
    }

    /// The same for Words: built when it opens, dropped when it closes,
    /// with what was typed and not saved saved then.
    fn sync_words(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Words;
        let open = self.words.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.words_engine() else {
                log::warn!("The Words page has no engine yet");
                return;
            };
            let controller = WordsController::keeping(engine, self.words_worker.clone());
            pages::words::show::bind(ui, &controller, Rc::new(FramePageShell));
            *self
                .words_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.words.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_words();
        }
    }

    /// Opens Words at its Suggestions card: for the Assistants page's Review
    /// button (`with_frame(|inner| inner.review_suggestions())`). With
    /// nothing waiting the card shows what was decided.
    pub(crate) fn review_suggestions(&self) {
        self.navigate(Page::Words);
        if let Some(words) = self.words.borrow().as_ref() {
            words.show_suggestions();
        }
    }

    fn drop_words(&self) {
        let controller = self.words.borrow_mut().take();
        if let Some(controller) = controller {
            controller.close();
        }
        *self
            .words_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Drops the GitHub backup page's state and empties what it showed, so
    /// the sign-in code and the account leave the window too.
    fn drop_github_backup(&self) {
        self.github_backup.borrow_mut().take();
        self.github_backup_network.detach();
        *self
            .github_backup_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        if let Ok(window) = self.window.try_borrow()
            && let Some(ui) = window.as_ref()
        {
            pages::github_backup::show::clear(ui);
        }
    }

    /// What the GitHub backup page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed; it never reaches
    /// GitHub or the credential store), or the real engine once it runs.
    fn github_backup_engine(&self) -> Option<Arc<dyn GitHubBackupEngine>> {
        if let Some(engine) = self.github_backup_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.github_backup_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreGitHubBackup(self.core()?)))
    }

    /// A proof run's GitHub backup fixture, made on first use.
    fn github_backup_fixture(&self) -> Option<Arc<FixtureGitHubBackup>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.github_backup_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    Arc::new(FixtureGitHubBackup::new(Some(
                        requests.with_file_name(GITHUB_BACKUP_CALLS_FILE),
                    )))
                })
                .clone(),
        )
    }

    fn drop_about(&self) {
        self.about.borrow_mut().take();
    }

    /// What the About page runs on: a test's engine, a proof run's fixture
    /// (made once), or the real engine once it runs.
    fn about_engine(&self) -> Option<Arc<dyn AboutEngine>> {
        if let Some(engine) = self.about_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(requests) = &self.requests {
            let fixture = Arc::new(FixtureAbout::new(Some(
                requests.with_file_name(ABOUT_CALLS_FILE),
            )));
            *self.about_fixture.borrow_mut() = Some(fixture.clone());
            *self.about_source.borrow_mut() = Some(fixture.clone());
            return Some(fixture);
        }
        Some(Arc::new(pages::about::engine::CoreAbout(self.core()?)))
    }

    fn drop_appearance(&self) {
        self.appearance.borrow_mut().take();
        *self
            .appearance_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What the Words page runs on: a test's engine, a proof run's fixture
    /// (made once, kept while the page is closed), or the real engine once
    /// it runs.
    fn words_engine(&self) -> Option<Arc<dyn WordsEngine>> {
        if let Some(engine) = self.words_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.words_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreWords(self.core()?)))
    }

    /// A proof run's Words engine, made on first use.
    fn words_fixture(&self) -> Option<Arc<FixtureWords>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.words_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    Arc::new(FixtureWords::new(Some(
                        requests.with_file_name(WORDS_CALLS_FILE),
                    )))
                })
                .clone(),
        )
    }

    fn drop_your_data(&self) {
        self.your_data.borrow_mut().take();
        *self
            .your_data_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn drop_microphone(&self) {
        // A test clip still recording keeps the old controller alive: it
        // must draw nothing on the page opened next.
        let controller = self.microphone.borrow_mut().take();
        if let Some(controller) = controller {
            controller.detach();
        }
        pages::microphone::show::unbind();
        *self
            .microphone_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What the Microphone page runs on: a test's engine and player, a
    /// proof run's fixtures (made once, kept while the page is closed), or
    /// the real engine and the shell's clip player once the engine runs.
    fn microphone_source(&self) -> Option<MicrophoneSource> {
        if let Some(source) = self.microphone_source.borrow().clone() {
            return Some(source);
        }
        if let Some(requests) = &self.requests {
            let engine = Arc::new(FixtureMicrophone::new(Some(
                requests.with_file_name(MICROPHONE_CALLS_FILE),
            )));
            *self.microphone_fixture.borrow_mut() = Some(engine.clone());
            let source: MicrophoneSource = (engine.clone(), engine.player());
            *self.microphone_source.borrow_mut() = Some(source.clone());
            return Some(source);
        }
        let core = self.core()?;
        let player = self
            .player
            .borrow_mut()
            .get_or_insert_with(|| Arc::new(SoundPlayer::default()))
            .clone();
        Some((
            Arc::new(pages::microphone::engine::CoreMicrophone(core)),
            player,
        ))
    }

    /// What the Appearance page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed; it announces its
    /// saves through the shell's state, as the real engine's host does), or
    /// the real engine once it runs.
    fn appearance_engine(&self) -> Option<Arc<dyn AppearanceEngine>> {
        if let Some(engine) = self.appearance_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(requests) = &self.requests {
            let state = self.state.clone();
            let fixture = Arc::new(
                FixtureAppearance::new(Some(requests.with_file_name(APPEARANCE_CALLS_FILE)))
                    .with_emit(move |event| state.apply(event)),
            );
            *self.appearance_fixture.borrow_mut() = Some(fixture.clone());
            *self.appearance_source.borrow_mut() = Some(fixture.clone());
            return Some(fixture);
        }
        Some(Arc::new(CoreAppearance(self.core()?)))
    }

    /// What the Your data page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed; nothing real is
    /// opened, cleared or written), or the real engine once it runs.
    fn your_data_engine(&self) -> Option<Arc<dyn YourDataEngine>> {
        if let Some(engine) = self.your_data_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(fixture) = self.your_data_fixture() {
            return Some(fixture);
        }
        Some(Arc::new(CoreYourData(self.core()?)))
    }

    /// A proof run's Your data fixture, made on first use.
    fn your_data_fixture(&self) -> Option<Arc<FixtureYourData>> {
        let requests = self.requests.as_ref()?;
        let mut fixture = self.your_data_fixture.borrow_mut();
        Some(
            fixture
                .get_or_insert_with(|| {
                    Arc::new(FixtureYourData::new(Some(
                        requests.with_file_name(YOUR_DATA_CALLS_FILE),
                    )))
                })
                .clone(),
        )
    }

    fn drop_history(&self) {
        let controller = self.history.borrow_mut().take();
        if let Some(controller) = controller {
            controller.stop_playback();
        }
        *self
            .history_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn drop_general(&self) {
        self.general.borrow_mut().take();
        *self
            .general_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What the General page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed), or the real
    /// engine once it runs.
    fn general_engine(&self) -> Option<Arc<dyn GeneralEngine>> {
        if let Some(engine) = self.general_source.borrow().clone() {
            return Some(engine);
        }
        if let Some(requests) = &self.requests {
            let fixture = Arc::new(FixtureGeneral::new(Some(
                requests.with_file_name(GENERAL_CALLS_FILE),
            )));
            *self.general_fixture.borrow_mut() = Some(fixture.clone());
            let fixture: Arc<dyn GeneralEngine> = fixture;
            *self.general_source.borrow_mut() = Some(fixture.clone());
            return Some(fixture);
        }
        Some(Arc::new(CoreGeneral(self.core()?)))
    }

    /// The same for Dictation: built when it opens, dropped when it closes.
    fn sync_dictation_page(&self, ui: &ScribeWindow) {
        let wanted = self.page.get() == Page::Dictation;
        let open = self.dictation_page.borrow().is_some();
        if wanted && !open {
            let Some(engine) = self.dictation_page_engine() else {
                log::warn!("The Dictation page has no engine yet");
                return;
            };
            let controller = DictationController::new(engine);
            pages::dictation_page::show::bind(ui, &controller);
            *self
                .dictation_page_events
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(controller.downgrade());
            *self.dictation_page.borrow_mut() = Some(controller.clone());
            controller.start();
        } else if !wanted && open {
            self.drop_dictation_page();
        }
    }

    fn drop_dictation_page(&self) {
        self.dictation_page.borrow_mut().take();
        *self
            .dictation_page_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// What the Dictation page runs on: a test's engine, a proof run's
    /// fixture (made once, kept while the page is closed), or the real
    /// engine once it runs.
    fn dictation_page_engine(&self) -> Option<Arc<dyn DictationEngine>> {
        if let Some(engine) = self.dictation_page_source.borrow().clone() {
            return Some(engine);
        }
        if self.requests.is_some() {
            return Some(self.dictation_page_fixture()?);
        }
        Some(Arc::new(CoreDictation(self.core()?)))
    }

    /// A proof run's Dictation page engine, made once.
    fn dictation_page_fixture(&self) -> Option<Arc<FixtureDictation>> {
        let requests = self.requests.as_ref()?;
        let fixture = self
            .dictation_page_fixture
            .borrow_mut()
            .get_or_insert_with(|| {
                Arc::new(FixtureDictation::new(Some(
                    requests.with_file_name(DICTATION_PAGE_CALLS_FILE),
                )))
            })
            .clone();
        Some(fixture)
    }

    /// What the History page runs on: a test's engine, a proof run's
    /// fixtures, or the real engine once it runs.
    fn history_source(&self) -> Option<HistorySource> {
        if let Some(source) = self.history_source.borrow().clone() {
            return Some(source);
        }
        if let Some(requests) = &self.requests {
            let (engine, player) = self
                .history_fixture
                .borrow_mut()
                .get_or_insert_with(|| {
                    let journal = Some(requests.with_file_name(HISTORY_CALLS_FILE));
                    (
                        Arc::new(FixtureHistory::new(12, journal.clone())),
                        Arc::new(FixturePlayer::new(journal, false)),
                    )
                })
                .clone();
            return Some((engine, player));
        }
        let core = self.core()?;
        let player = self
            .player
            .borrow_mut()
            .get_or_insert_with(|| Arc::new(SoundPlayer::default()))
            .clone();
        Some((Arc::new(CoreHistory(core)), player))
    }

    /// `--frame-proof`: acts on the History fixtures (made if need be).
    fn history_fixture_do<R>(
        &self,
        act: impl FnOnce(&Arc<FixtureHistory>, &Arc<FixturePlayer>) -> R,
    ) -> Option<R> {
        if self.history_fixture.borrow().is_none() {
            let _ = self.history_source();
        }
        let fixture = self.history_fixture.borrow();
        fixture.as_ref().map(|(engine, player)| act(engine, player))
    }

    /// The open History page reads its settings and first page again.
    fn reload_history(&self) {
        let controller = self.history.borrow().clone();
        if let Some(controller) = controller {
            controller.start();
        }
    }

    /// A confirm dialog that keeps showing, busy, after its confirm until
    /// the page says it is done (`then` gets that `done`).
    fn ask_waiting(&self, dialog: &Dialog, then: OnConfirm) {
        let asked_in = Rc::new(Cell::new(0));
        let turn = asked_in.clone();
        self.ask(
            dialog,
            Box::new(move |yes| {
                if yes {
                    let turn = turn.get();
                    then(Box::new(move || {
                        let _ = slint::invoke_from_event_loop(move || {
                            with_frame(|inner| inner.close_waiting_dialog(turn));
                        });
                    }));
                }
            }),
        );
        asked_in.set(self.dialog_turn.get());
        self.dialog_waits.set(true);
    }

    fn close_waiting_dialog(&self, turn: u64) {
        if self.dialog_turn.get() == turn
            && self.dialog_waits.replace(false)
            && let Some(ui) = self.window.borrow().as_ref()
        {
            ui.set_dialog_open(false);
        }
    }

    fn navigate(&self, page: Page) {
        if !self.in_sidebar(page) {
            log::warn!(
                "The {} page is not in the sidebar; staying put",
                page.label()
            );
            return;
        }
        self.page.set(page);
        self.landed_on.borrow_mut().clear();
        if let Some(ui) = self.window.borrow().as_ref() {
            self.show_page(ui);
        }
    }

    fn search(&self, query: &str) {
        let developer = self.look.borrow().developer;
        let hits = if self.unfinished_pages.get() {
            settings_search::search_with_unfinished(query, developer)
        } else {
            settings_search::search(query, developer)
        };
        if let Some(ui) = self.window.borrow().as_ref() {
            let model: Vec<SearchHit> = hits
                .iter()
                .map(|entry| SearchHit {
                    label: entry.label.into(),
                    page: entry.page.label().into(),
                })
                .collect();
            ui.set_hits(ModelRc::new(VecModel::from(model)));
        }
        *self.hits.borrow_mut() = hits;
    }

    fn choose_hit(&self, index: usize) {
        let Some(entry) = self.hits.borrow().get(index).copied() else {
            return;
        };
        self.navigate(entry.page);
        *self.landed_on.borrow_mut() = entry.target().to_string();
        log::info!(
            "Settings search went to \"{}\" on the {} page",
            entry.target(),
            entry.page.label()
        );
        if let Some(ui) = self.window.borrow().as_ref() {
            self.show_page(ui);
        }
    }

    fn open(self: &Rc<Self>, focus: bool, page: Option<Page>) -> Result<(), slint::PlatformError> {
        if let Some(page) = page {
            self.navigate(page);
        }
        if let Some(ui) = self.window.borrow().as_ref() {
            if focus {
                reveal(ui);
            }
            return Ok(());
        }
        self.refresh_settings();
        let ui = ScribeWindow::new()?;
        self.wire(&ui);
        let look = self.look.borrow().clone();
        apply_look(&ui, &look);
        ui.set_dev(self.dev);
        ui.set_groups(self.groups());
        self.show_page(&ui);
        let (dictation, can_start) = dictation_of(&self.state.view().status);
        ui.set_dictation(dictation);
        ui.set_can_start(can_start);
        self.show_updates_on(&ui);
        self.toasts.show_in(&ui);
        let maximize = self.place(&ui, &look);
        if on_winit() {
            watch_window_events(&ui);
        }
        // Made unseen (`select_backend`): it is shown once it has its frame.
        // Slint makes the native window after `show` returns, so the hook
        // keeps saying so until it exists.
        CREATING_FRAME.set(on_winit());
        if let Err(error) = ui.show() {
            CREATING_FRAME.set(false);
            return Err(error);
        }
        if on_winit() {
            // winit makes the native window on its next turn of the event
            // loop, not in `show`: its frame, maximizing it and showing it
            // wait for it (the Stage 3 proof saw a window shown behind,
            // unasked, when they did not).
            let weak = ui.as_weak();
            let spawned = slint::spawn_local(async move {
                use slint::winit_030::WinitWindowAccessor;
                let Some(ui) = weak.upgrade() else {
                    CREATING_FRAME.set(false);
                    return;
                };
                let made = ui.window().winit_window().await;
                CREATING_FRAME.set(false);
                if let Err(error) = made {
                    log::warn!("The main window was never made: {error}");
                    return;
                }
                set_text_stroke(&ui);
                #[cfg(windows)]
                if let Some(window) = crate::win::hwnd_of(ui.window()) {
                    crate::win::frame_window(window);
                    if !maximize && !focus {
                        crate::win::show_inactive(window);
                    }
                }
                if maximize {
                    ui.window().set_maximized(true);
                }
                if focus {
                    reveal(&ui);
                }
            });
            if let Err(error) = spawned {
                log::warn!("The main window could not be brought forward: {error}");
            }
        } else {
            if maximize {
                ui.window().set_maximized(true);
            }
            if focus {
                reveal(&ui);
            }
        }
        set_scale(&ui);
        let shown = ui.window().size().to_logical(ui.window().scale_factor());
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) =
            logical(shown.width, shown.height);
        *self.window.borrow_mut() = Some(ui);
        log::info!(
            "The main window opened ({}, {} page)",
            if focus {
                "in front"
            } else {
                "without the focus"
            },
            self.page.get().label()
        );
        Ok(())
    }

    /// Gives the new window its size and place before it is shown: where
    /// it was when it closed, or a first opening's (`placement`). Returns
    /// whether to maximize it once shown.
    fn place(&self, ui: &ScribeWindow, look: &Look) -> bool {
        #[cfg(windows)]
        if on_winit() {
            use crate::placement;
            let Some((primary, monitor_scale)) = crate::win::primary_work_area() else {
                return false;
            };
            // A forced scale (SLINT_SCALE_FACTOR, which the proofs use) is
            // the one Slint draws at.
            let scale = std::env::var("SLINT_SCALE_FACTOR")
                .ok()
                .and_then(|text| text.trim().parse::<f32>().ok())
                .filter(|scale| *scale > 0.0)
                .unwrap_or(monitor_scale);
            let bar = (32.0 * scale).round() as i32;
            // The window's rectangle holds invisible borders around what is
            // seen (`win::frame_window`); winit sizes a frameless window as
            // if it had none, so it is given the whole rectangle.
            let (left, top, right, bottom) = crate::win::frame_insets(crate::win::primary_dpi());
            let (rect, maximized) = match self.remembered.get() {
                Some(remembered) => (
                    placement::reopen_at(remembered.rect, bar, &crate::win::work_areas(), primary),
                    remembered.maximized,
                ),
                None => {
                    let area = (
                        f64::from(primary.w) / f64::from(scale),
                        f64::from(primary.h) / f64::from(scale),
                    );
                    let (w, h) = placement::first_size(look.saved_size, area);
                    let size = (
                        (w * f64::from(scale)).round() as i32,
                        (h * f64::from(scale)).round() as i32,
                    );
                    // What is seen goes in the middle.
                    let seen = placement::centered(size, primary);
                    let rect = crate::place::Rect {
                        x: seen.x - left,
                        y: seen.y - top,
                        w: seen.w + left + right,
                        h: seen.h + top + bottom,
                    };
                    (rect, false)
                }
            };
            ui.window()
                .set_size(slint::PhysicalSize::new(rect.w as u32, rect.h as u32));
            ui.window()
                .set_position(slint::PhysicalPosition::new(rect.x, rect.y));
            log::info!(
                "The main window goes to {},{} at {}x{} pixels (scale {scale}){}",
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                if maximized { ", maximized" } else { "" }
            );
            return maximized;
        }
        let (w, h) = look.saved_size.unwrap_or((1120.0, 760.0));
        ui.window()
            .set_size(slint::LogicalSize::new(w as f32, h as f32));
        false
    }

    fn wire(self: &Rc<Self>, ui: &ScribeWindow) {
        let weak = Rc::downgrade(self);
        let me = move || weak.upgrade();
        let get = me.clone();
        ui.on_navigate(move |index| {
            if let (Some(inner), Some(page)) = (get(), Page::from_index(index as usize)) {
                inner.navigate(page);
            }
        });
        let get = me.clone();
        ui.on_search(move |query| {
            if let Some(inner) = get() {
                inner.search(&query);
            }
        });
        let get = me.clone();
        ui.on_choose_hit(move |index| {
            if let Some(inner) = get() {
                inner.choose_hit(index as usize);
                if let Some(ui) = inner.window.borrow().as_ref() {
                    ui.invoke_search_done();
                }
            }
        });
        let get = me.clone();
        ui.on_start(move || {
            if let Some(inner) = get() {
                inner.start();
            }
        });
        let get = me.clone();
        ui.on_stop(move || {
            if let Some(inner) = get() {
                inner.dictate(Intent::Stop);
            }
        });
        let get = me.clone();
        ui.on_discard(move || {
            if let Some(inner) = get() {
                inner.dictate(Intent::Cancel);
            }
        });
        let get = me.clone();
        let window = ui.as_weak();
        ui.on_title_pressed(move || {
            if let (Some(inner), Some(ui)) = (get(), window.upgrade()) {
                inner.title_pressed(&ui);
            }
        });
        let window = ui.as_weak();
        ui.on_close_clicked(move || {
            if let Some(ui) = window.upgrade() {
                // The same path as Alt+F4 and Windows' own close.
                request_close(&ui);
            }
        });
        let get = me.clone();
        ui.on_dialog_answered(move |yes| {
            if let Some(inner) = get() {
                inner.answered(yes);
            }
        });
        let size = self.size.clone();
        let window = ui.as_weak();
        ui.on_resized(move |width, height| {
            *size.lock().unwrap_or_else(PoisonError::into_inner) = logical(width, height);
            if let Some(ui) = window.upgrade() {
                set_scale(&ui);
                set_text_stroke(&ui);
            }
        });
        let get = me.clone();
        ui.global::<FrameSlots>().on_open_about(move || {
            if let Some(inner) = get() {
                // "See what changed" lands on the release notes, as today's
                // `requestAboutTab("release-notes")`; also when About is
                // already open.
                let open = inner.about.borrow().clone();
                match open {
                    Some(about) => about.set_tab(AboutTab::Releases),
                    None => inner.about_tab.set(Some(AboutTab::Releases)),
                }
                inner.navigate(Page::About);
            }
        });
        let get = me.clone();
        ui.global::<FrameSlots>().on_open_general(move || {
            if let Some(inner) = get() {
                inner.navigate(Page::General);
            }
        });
        let get = me.clone();
        ui.global::<FrameSlots>().on_dismiss_whats_new(move || {
            let screens = get().and_then(|inner| inner.updates.borrow().clone());
            if let Some(screens) = screens {
                screens.dismiss_whats_new();
            }
        });
        let get = me.clone();
        ui.global::<FrameSlots>().on_dismiss_overlay(move || {
            let screens = get().and_then(|inner| inner.updates.borrow().clone());
            if let Some(screens) = screens {
                screens.dismiss_overlay();
            }
        });
        // The Updates card's buttons and switches (General).
        let slots = ui.global::<FrameSlots>();
        let screens = {
            let get = me.clone();
            move || get().and_then(|inner| inner.updates.borrow().clone())
        };
        let s = screens.clone();
        slots.on_check(move || s().iter().for_each(UpdateScreens::check));
        let s = screens.clone();
        slots.on_install(move || s().iter().for_each(UpdateScreens::install));
        let s = screens.clone();
        slots.on_download(move || s().iter().for_each(UpdateScreens::download));
        let s = screens.clone();
        slots.on_view_releases(move || s().iter().for_each(UpdateScreens::view_releases));
        let s = screens.clone();
        slots.on_toggle_auto_check(move |on| {
            if let Some(screens) = s() {
                screens.set_setting(update_view::UpdateSetting::AutoCheck, on);
            }
        });
        let s = screens.clone();
        slots.on_toggle_auto_install(move |on| {
            if let Some(screens) = s() {
                screens.set_setting(update_view::UpdateSetting::AutoInstall, on);
            }
        });
        let s = screens.clone();
        slots.on_toggle_beta(move |on| {
            if let Some(screens) = s() {
                screens.set_setting(update_view::UpdateSetting::Beta, on);
            }
        });
        // A link in release notes (the Updates card, the update screen).
        let s = screens;
        ui.global::<NoteLinks>().on_open(move |url| {
            if let Some(screens) = s() {
                screens.open_note_link(&url);
            }
        });
        // The update screen's background drags the window, as the title
        // bar does (a double click maximizes it too, as on today's drag
        // region).
        let get = me.clone();
        let window = ui.as_weak();
        ui.global::<FrameSlots>().on_drag_window(move || {
            if let (Some(inner), Some(ui)) = (get(), window.upgrade()) {
                inner.title_pressed(&ui);
            }
        });
        let get = me;
        ui.window().on_close_requested(move || match get() {
            Some(inner) => inner.close_response(),
            None => slint::CloseRequestResponse::HideWindow,
        });
    }

    /// A press on the title bar: the second press of a double click
    /// maximizes or restores the window; any other starts Windows' own move
    /// at once, so the window follows the pointer from the first pixel (and
    /// snaps to the screen's edges). Tauri's drag region does the same.
    fn title_pressed(&self, ui: &ScribeWindow) {
        #[cfg(windows)]
        if on_winit() {
            let now = std::time::Instant::now();
            let at = crate::win::cursor();
            let (time, w, h) = crate::win::double_click();
            let double = self.title_press.get().is_some_and(|(then, from)| {
                now.duration_since(then) <= time
                    && (at.0 - from.0).abs() <= w / 2
                    && (at.1 - from.1).abs() <= h / 2
            });
            if double {
                self.title_press.set(None);
                let maximized = ui.window().is_maximized();
                ui.window().set_maximized(!maximized);
                return;
            }
            self.title_press.set(Some((now, at)));
            use slint::winit_030::WinitWindowAccessor;
            ui.window().with_winit_window(|window| {
                if let Err(error) = window.drag_window() {
                    log::warn!("The window could not be dragged: {error}");
                }
            });
            return;
        }
        let _ = ui;
    }

    fn dictate(&self, intent: Intent) {
        match self.core() {
            Some(core) => dictation_worker::submit(&core, intent),
            None => log::warn!("The engine is not running yet; dropped {intent:?}"),
        }
    }

    /// The window's Start button. With no speech model to use, the page that
    /// has them opens instead of a recording that could not be transcribed.
    /// The engine reads its database and the models' files for the answer,
    /// so it is asked on a thread of its own.
    fn start(&self) {
        let Some(core) = self.core() else {
            log::warn!("The engine is not running yet; dropped the Start button");
            return;
        };
        std::thread::spawn(move || {
            let Some(blocker) = scribe_core::model_manager::dictation_blocker(&core) else {
                dictation_worker::submit(&core, Intent::StartFromTray);
                return;
            };
            log::info!("Start opened the models page. {}", blocker.message);
            let shown = slint::invoke_from_event_loop(|| {
                with_frame(|inner| {
                    if let Err(error) = inner.open(true, Some(Page::ModelsLanguage)) {
                        log::warn!("The main window could not be opened: {error}");
                    }
                });
            });
            if let Err(error) = shown {
                log::warn!("The models page could not be opened: {error}");
            }
        });
    }

    fn close_requested(self: &Rc<Self>) {
        let window = self.window.borrow().as_ref().map(ComponentHandle::as_weak);
        if let Some(ui) = window.and_then(|weak| weak.upgrade()) {
            request_close(&ui);
        }
    }

    /// What a close request does: hide to the tray and destroy the window,
    /// or end the shell when "Minimize to tray" is off (read now, as the
    /// Tauri shell reads it).
    fn close_response(self: &Rc<Self>) -> slint::CloseRequestResponse {
        if let Some(settings) = self.core_settings() {
            self.look.borrow_mut().minimize_to_tray = settings.minimize_to_tray;
        }
        if self.look.borrow().minimize_to_tray {
            self.to_tray();
            slint::CloseRequestResponse::HideWindow
        } else {
            log::info!("The main window was closed with \"Minimize to tray\" off; quitting");
            let quit = self.quit.borrow().clone();
            if let Some(quit) = quit {
                quit();
            }
            slint::CloseRequestResponse::KeepWindowShown
        }
    }

    /// Remembers where the window is, hides it and destroys it once the
    /// close is handled. Its memory goes back; the shell stays in the tray.
    fn to_tray(self: &Rc<Self>) {
        self.remember();
        // A dialog left open is cancelled.
        if let Some(answer) = self.answer.borrow_mut().take() {
            answer(false);
        }
        let me = Rc::downgrade(self);
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(inner) = me.upgrade() {
                inner.destroy();
            }
        });
    }

    fn remember(&self) {
        #[cfg(windows)]
        if let Some(ui) = self.window.borrow().as_ref()
            && let Some(hwnd) = crate::win::hwnd_of(ui.window())
        {
            let remembered = Remembered {
                rect: crate::win::normal_bounds(hwnd),
                maximized: crate::win::is_maximized(hwnd),
            };
            log::info!(
                "The main window was at {},{} at {}x{} pixels{}",
                remembered.rect.x,
                remembered.rect.y,
                remembered.rect.w,
                remembered.rect.h,
                if remembered.maximized {
                    ", maximized"
                } else {
                    ""
                }
            );
            self.remembered.set(Some(remembered));
        }
    }

    fn destroy(&self) {
        let window = self.window.borrow_mut().take();
        if let Some(ui) = window {
            let _ = ui.hide();
            drop(ui);
            log::info!("The main window closed; its window is destroyed");
        }
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.hits.borrow_mut().clear();
        self.drop_pages();
        self.dialog_waits.set(false);
    }

    /// Hides the window to the tray whatever "Minimize to tray" says: the
    /// dashboard hotkey's second press, as today's `toggle_dashboard`.
    fn hide_to_tray(self: &Rc<Self>) {
        if self.window.borrow().is_some() {
            self.to_tray();
            if let Some(ui) = self.window.borrow().as_ref() {
                let _ = ui.hide();
            }
        }
    }

    fn ask(&self, dialog: &Dialog, answered: Answer) {
        let window = self.window.borrow();
        let Some(ui) = window.as_ref() else {
            answered(false);
            return;
        };
        // One at a time: a dialog already open is cancelled first.
        let previous = self.answer.borrow_mut().take();
        if let Some(previous) = previous {
            previous(false);
        }
        self.dialog_waits.set(false);
        self.dialog_turn.set(self.dialog_turn.get() + 1);
        *self.dialog.borrow_mut() = dialog.clone();
        *self.answer.borrow_mut() = Some(answered);
        ui.set_dialog(dialog.spec());
        ui.set_dialog_option(false);
        ui.set_dialog_open(true);
    }

    fn answered(&self, yes: bool) {
        if let Some(ui) = self.window.borrow().as_ref() {
            if yes && self.dialog_waits.get() {
                // It stays, busy, until the page is done.
                let mut spec = self.dialog.borrow().spec();
                spec.busy = true;
                ui.set_dialog(spec);
            } else {
                self.dialog_waits.set(false);
                ui.set_dialog_open(false);
            }
        }
        let answer = self.answer.borrow_mut().take();
        if let Some(answer) = answer {
            answer(yes);
        }
    }

    /// `--frame-proof`: acts on the request file's lines.
    fn read_requests(self: &Rc<Self>) {
        let Some(path) = self.requests.as_ref() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let _ = std::fs::remove_file(path);
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let (Some(verb), rest) = (words.next(), words.collect::<Vec<_>>()) else {
                continue;
            };
            log::info!("Proof run: {line}");
            match (verb, rest.as_slice()) {
                ("theme", [name]) => {
                    let mut look = self.look.borrow().clone();
                    look.theme = (*name).to_string();
                    self.set_look(look);
                }
                ("custom", [background, surface, accent, text, muted]) => {
                    let mut look = self.look.borrow().clone();
                    look.custom = CustomTheme {
                        background: (*background).to_string(),
                        surface: (*surface).to_string(),
                        accent: (*accent).to_string(),
                        text: (*text).to_string(),
                        text_muted: (*muted).to_string(),
                    };
                    self.set_look(look);
                }
                ("developer", [on]) => {
                    let mut look = self.look.borrow().clone();
                    look.developer = *on == "on";
                    self.set_look(look);
                }
                // The text stroke (`Theme.text-stroke`), for the look
                // proof's measurements.
                ("stroke", [px]) => {
                    if let (Ok(px), Some(ui)) = (px.parse::<f32>(), self.window.borrow().as_ref()) {
                        ui.global::<Theme>().set_text_stroke(px);
                    }
                }
                // The "DEV" badge, off for pictures beside today's stable
                // window.
                ("badge", [on]) => {
                    if let Some(ui) = self.window.borrow().as_ref() {
                        ui.set_show_badge(*on == "on");
                    }
                }
                ("page", words) => {
                    if let Some(page) = Page::from_label(&words.join(" ")) {
                        self.navigate(page);
                    }
                }
                ("size", [w, h]) => {
                    if let (Ok(w), Ok(h), Some(ui)) = (
                        w.parse::<f32>(),
                        h.parse::<f32>(),
                        self.window.borrow().as_ref(),
                    ) {
                        set_seen_size(ui, w, h);
                    }
                }
                // The update engine's state, as an engine event brings it.
                ("update", [name]) => {
                    let fixture = self.fixture.borrow().clone();
                    let screens = self.updates.borrow().clone();
                    match (fixture, screens, fixtures::engine_state(name)) {
                        (Some(fixture), Some(screens), Some(snapshot)) => {
                            fixture.set_snapshot(snapshot.clone());
                            screens.on_event(&CoreEvent::UpdateState(snapshot));
                        }
                        _ => log::warn!("Proof run: no update state {name}"),
                    }
                }
                // A "What's new" card pending for the version the fixtures
                // run (the bundled CHANGELOG has its notes), or none; read
                // again as at a start.
                ("whats-new", [on]) => {
                    let fixture = self.fixture.borrow().clone();
                    let screens = self.updates.borrow().clone();
                    if let (Some(fixture), Some(screens)) = (fixture, screens) {
                        fixture.set_whats_new((*on == "on").then(|| fixtures::CURRENT.to_string()));
                        screens.load();
                    }
                }
                // The History page's fixtures.
                ("history", ["words"]) => {
                    self.history_fixture_do(|engine, _| engine.set_words_scene());
                    self.reload_history();
                }
                // A dictation is saved, as the engine's event says it.
                ("history-dictated", []) => {
                    self.history_fixture_do(|engine, _| engine.dictate());
                    if let Some(page) = self.history.borrow().as_ref() {
                        page.on_event(&pages::history::fixtures::dictated());
                    }
                }
                ("history-change", [id, words @ ..]) => {
                    let text = words.join(" ");
                    self.history_fixture_do(|engine, _| engine.set_text(id, &text));
                }
                ("history", [scene]) => match pages::history::fixtures::scene_size(scene) {
                    Some(count) => {
                        self.history_fixture_do(|engine, _| engine.set_count(count));
                        self.reload_history();
                    }
                    None => log::warn!("Proof run: no History scene {scene}"),
                },
                // The page's states for pictures, through the same
                // callbacks its controls call: a search, an open row, two
                // rows combined, a row's delete dialog.
                ("history-query", words) => {
                    let text = words.join(" ");
                    if let Some(ui) = self.window.borrow().as_ref() {
                        let data = ui.global::<HistoryData>();
                        data.set_query(text.as_str().into());
                        data.invoke_query_edited(text.into());
                    }
                }
                ("history-open", [id]) => {
                    if let Some(ui) = self.window.borrow().as_ref() {
                        ui.global::<HistoryData>()
                            .invoke_toggle_expand((*id).into());
                    }
                }
                ("history-combine", ids) => {
                    if let Some(ui) = self.window.borrow().as_ref() {
                        let data = ui.global::<HistoryData>();
                        for id in ids {
                            data.invoke_toggle_select((*id).into());
                        }
                        data.invoke_combine();
                    }
                }
                ("history-delete", [id]) => {
                    if let Some(ui) = self.window.borrow().as_ref() {
                        ui.global::<HistoryData>().invoke_delete((*id).into());
                    }
                }
                ("history-fail", words) => {
                    let message = words.join(" ");
                    self.history_fixture_do(|engine, _| engine.fail_next(&message));
                }
                // The GitHub backup page's fixture and states
                // (`pages::github_backup::show::proof_request`).
                ("github-backup", words) => match self.github_backup_fixture() {
                    Some(fixture) => {
                        let window = self.window.borrow();
                        pages::github_backup::show::proof_request(window.as_ref(), &fixture, words);
                    }
                    None => log::warn!("Proof run: no GitHub backup fixture"),
                },
                ("home", [scene]) => {
                    // The fixture is made here if the page has not opened.
                    let _ = self.home_engine();
                    let known = self
                        .home_fixture
                        .borrow()
                        .as_ref()
                        .is_some_and(|fixture| fixture.set_scene(scene));
                    if !known {
                        log::warn!("Proof run: no Home scene {scene}");
                    }
                    // An open page reads the new scene afresh.
                    if self.page.get() == Page::Home {
                        self.drop_home();
                        if let Some(ui) = self.window.borrow().as_ref() {
                            self.sync_pages(ui);
                        }
                    }
                }
                ("home-fail", [call, words @ ..]) => match self.home_fixture.borrow().as_ref() {
                    Some(fixture) => fixture.fail_next(call, &words.join(" ")),
                    None => log::warn!("Proof run: the Home page has not opened yet"),
                },
                ("home-words", [count]) => {
                    // A change the page did not make, and the event after
                    // it: the read it brings changes the Custom words cell
                    // while the keyboard is elsewhere on the page.
                    let count = count.parse::<usize>().unwrap_or(0);
                    match self.home_fixture.borrow().as_ref() {
                        Some(fixture) => fixture.edit(|state| {
                            state.settings.vocabulary_prompt = "Scribe ".repeat(count)
                        }),
                        None => log::warn!("Proof run: the Home page has not opened yet"),
                    }
                    if let Some(page) = self.home.borrow().clone() {
                        page.on_event(&CoreEvent::AppState(AppStateSnapshot {
                            status: AppStatus::Idle,
                            error: None,
                            updated_at: chrono::Utc::now(),
                        }));
                    }
                }
                ("home-live", []) => match self.home.borrow().clone() {
                    // The words of a dictation in progress, as the engine's
                    // events bring them (the fixture's invented words).
                    Some(page) => {
                        page.on_event(&CoreEvent::PartialTranscript(PartialTranscriptEvent {
                            session_id: "proof".into(),
                            text: pages::home::fixtures::LIVE_TEXT.into(),
                            segments: 1,
                            finalized: false,
                        }))
                    }
                    None => log::warn!("Proof run: the Home page is not open"),
                },
                ("transcribe", words) => {
                    if let Some(requests) = &self.requests {
                        let fixture = self.transcribe_fixture_for(requests);
                        let controller = self.transcribe.borrow().clone();
                        pages::transcribe::show::proof_request(
                            controller.as_ref(),
                            &fixture,
                            words,
                        );
                    }
                }
                ("appearance-fail", words) => match self.appearance_fixture.borrow().as_ref() {
                    Some(fixture) => fixture.fail_next(&words.join(" ")),
                    None => log::warn!("Proof run: the Appearance page has not opened yet"),
                },
                // The Local AI page's fixture (made here if the page has
                // not opened): a scene's settings and server, read when the
                // page opens next; the server Test connection meets; the
                // next save or transform refused; a slow server held and
                // let go. No request reaches a real server.
                (
                    "local-ai"
                    | "local-ai-server"
                    | "local-ai-fail"
                    | "local-ai-transform-fail"
                    | "local-ai-hold",
                    words,
                ) => match self.local_ai_fixture() {
                    Some(fixture) => match (verb, words) {
                        ("local-ai", [scene]) => match pages::local_ai::fixtures::scene(scene) {
                            Some(scene) => fixture.set_scene(&scene),
                            None => log::warn!("Proof run: no Local AI scene {scene}"),
                        },
                        ("local-ai-server", [server]) => {
                            match pages::local_ai::fixtures::server(server) {
                                Some(server) => fixture.set_server(server),
                                None => log::warn!("Proof run: no Local AI server {server}"),
                            }
                        }
                        ("local-ai-fail", words) => fixture.fail_next(&words.join(" ")),
                        ("local-ai-transform-fail", words) => {
                            fixture.fail_transform(&words.join(" "))
                        }
                        ("local-ai-hold", ["on"]) => fixture.hold(),
                        ("local-ai-hold", ["off"]) => fixture.release(),
                        _ => log::warn!("Proof run: not a Local AI request"),
                    },
                    None => log::warn!("Proof run: no Local AI fixture"),
                },
                ("hotkeys-fail" | "hotkeys-refuse" | "hotkeys-local-ai", words) => {
                    // The fixture is made here if the page has not opened.
                    let _ = self.hotkeys_engine();
                    if let Some(fixture) = self.hotkeys_fixture.borrow().as_ref() {
                        match verb {
                            "hotkeys-fail" => fixture.fail_next(&words.join(" ")),
                            "hotkeys-refuse" => fixture.refuse(&words.join(" ")),
                            _ => fixture.set_local_ai(words.first() == Some(&"on")),
                        }
                    }
                }
                ("appearance-custom", [background, surface, accent, text, muted]) => {
                    // The fixture is made here if the page has not opened.
                    let _ = self.appearance_engine();
                    if let Some(fixture) = self.appearance_fixture.borrow().as_ref() {
                        fixture.set_custom(CustomTheme {
                            background: (*background).to_string(),
                            surface: (*surface).to_string(),
                            accent: (*accent).to_string(),
                            text: (*text).to_string(),
                            text_muted: (*muted).to_string(),
                        });
                    }
                }
                ("history-analysis" | "history-disabled", [on]) => {
                    let on = *on == "on";
                    self.history_fixture_do(|engine, _| {
                        let mut settings = engine.settings().unwrap_or_default();
                        if verb == "history-analysis" {
                            settings.notes_analysis_enabled = on;
                        } else {
                            settings.history_enabled = !on;
                        }
                        engine.set_settings(settings);
                    });
                    self.reload_history();
                }
                ("history-player", [mode]) => {
                    let hold = *mode == "hold";
                    let journal = path.with_file_name(HISTORY_CALLS_FILE);
                    let engine = self.history_fixture_do(|engine, _| engine.clone());
                    if let Some(engine) = engine {
                        *self.history_fixture.borrow_mut() =
                            Some((engine, Arc::new(FixturePlayer::new(Some(journal), hold))));
                        // The page takes the new player when it opens again.
                        let page = self.page.get();
                        if page == Page::History {
                            self.drop_pages();
                            if let Some(ui) = self.window.borrow().as_ref() {
                                self.sync_pages(ui);
                            }
                        }
                    }
                }
                // The About page's tab, and its fixture's next failure.
                ("about-tab", [name]) => {
                    let open = self.about.borrow().clone();
                    match (open, AboutTab::from_name(name)) {
                        (Some(about), Some(tab)) => about.set_tab(tab),
                        _ => log::warn!("Proof run: no About page open or no tab {name}"),
                    }
                }
                // What the window itself says has the keyboard focus and
                // which page is open, beside what UI Automation reports.
                ("focus-report", []) => {
                    let report = self
                        .window
                        .borrow()
                        .as_ref()
                        .map(|ui| focus_report(ui, self.page.get()))
                        .unwrap_or_else(|| "window: none".to_string());
                    if let Err(error) =
                        std::fs::write(path.with_file_name(FOCUS_REPORT_FILE), report)
                    {
                        log::warn!("Proof run: the focus report could not be written: {error}");
                    }
                }
                // Slint's keyboard focus at none (`clear_focus`).
                ("focus-none", []) => {
                    if let Some(ui) = self.window.borrow().as_ref() {
                        clear_focus(ui);
                    }
                }
                ("about-fail", words) => {
                    let message = words.join(" ");
                    let _ = self.about_engine();
                    match self.about_fixture.borrow().as_ref() {
                        Some(fixture) => fixture.fail_next(&message),
                        None => log::warn!("Proof run: the About engine is no fixture"),
                    }
                }
                // The Words page's fixture (`pages::words::proof_request`);
                // a scene opens the page afresh on it. And the Assistants
                // page's Review button.
                ("words", ["review"]) => self.review_suggestions(),
                ("words", args) => {
                    let Some(fixture) = self.words_fixture() else {
                        continue;
                    };
                    let page = self.words.borrow().clone();
                    if let Some(scene) = pages::words::proof_request(&fixture, page.as_ref(), args)
                    {
                        if page.is_some() {
                            self.drop_words();
                            if let Some(ui) = self.window.borrow().as_ref() {
                                self.sync_pages(ui);
                            }
                        }
                        if let Some(page) = self.words.borrow().as_ref() {
                            page.stage(&scene);
                        }
                    }
                }
                // The Dictation page's fixture: its settings for a scene
                // (read again by an open page), or its next save refused.
                ("dictation-page", [scene]) => {
                    match (
                        self.dictation_page_fixture(),
                        pages::dictation_page::fixtures::scene(scene),
                    ) {
                        (Some(fixture), Some(settings)) => {
                            fixture.set_settings(settings);
                            if let Some(page) = self.dictation_page.borrow().as_ref() {
                                page.start();
                            }
                        }
                        _ => log::warn!("Proof run: no Dictation scene {scene}"),
                    }
                }
                // The stored settings for a scene, not read by an open page
                // until its Refresh (the proof waits on Refresh's answer).
                ("dictation-page-store", [scene]) => {
                    match (
                        self.dictation_page_fixture(),
                        pages::dictation_page::fixtures::scene(scene),
                    ) {
                        (Some(fixture), Some(settings)) => fixture.set_settings(settings),
                        _ => log::warn!("Proof run: no Dictation scene {scene}"),
                    }
                }
                ("dictation-page-fail", words) => {
                    if let Some(fixture) = self.dictation_page_fixture() {
                        fixture.fail_next(&words.join(" "));
                    }
                }
                // The General page's fixture: the next save is refused with
                // this message.
                ("general-fail", words) => {
                    let message = words.join(" ");
                    if self.general_fixture.borrow().is_none() {
                        let _ = self.general_engine();
                    }
                    match self.general_fixture.borrow().as_ref() {
                        Some(fixture) => fixture.fail_next(&message),
                        None => log::warn!("Proof run: General has no fixture engine"),
                    }
                }
                // A switch flipped through the open page's controller, as
                // its click does (`general-flip launchAtStartup on`).
                ("general-flip", [key, on]) => {
                    let page = self.general.borrow().clone();
                    match (page, Switch::ALL.into_iter().find(|s| s.key() == *key)) {
                        (Some(page), Some(switch)) => page.flip(switch, *on == "on"),
                        _ => log::warn!("Proof run: no open General page or no switch {key}"),
                    }
                }
                // The Your data page's fixture and states
                // (`pages::your_data::show::proof_request`).
                ("your-data", words) => match self.your_data_fixture() {
                    Some(fixture) => {
                        let window = self.window.borrow();
                        pages::your_data::show::proof_request(window.as_ref(), &fixture, words);
                    }
                    None => log::warn!("Proof run: no Your data fixture"),
                },
                // The same for the Assistants page
                // (`pages::assistants::show::proof_request`).
                ("assistants", words) => match self.assistants_fixture() {
                    Some(fixture) => {
                        let window = self.window.borrow();
                        let page = self.assistants.borrow().clone();
                        pages::assistants::show::proof_request(
                            window.as_ref(),
                            &fixture,
                            page.as_ref(),
                            words,
                        );
                    }
                    None => log::warn!("Proof run: no Assistants fixture"),
                },
                // The question as the key will ask it, and the same for the
                // Timeline (`pages::timeline::show::proof_request`).
                ("timeline", ["ask-last"]) => {
                    let now = self.timeline_fixture().map(|(fixture, _)| fixture.time());
                    if let Some(now) = now {
                        self.ask_delete_last_minutes(now);
                    }
                }
                ("timeline", words) => match self.timeline_fixture() {
                    Some((fixture, _)) => {
                        let page = self.timeline();
                        pages::timeline::show::proof_request(&fixture, page.as_ref(), words);
                    }
                    None => log::warn!("Proof run: no Timeline fixture"),
                },
                // Waits until the Listening page's work is done, then
                // answers: a proof run that counts its calls needs that.
                ("listening-idle", []) => match self.listening.borrow().clone() {
                    Some(page) => {
                        page.wait_idle();
                        let _ = std::fs::write(path.with_file_name(ANSWER_FILE), "idle");
                    }
                    None => log::warn!("Proof run: the Listening page is not open"),
                },
                // The Listening page's fixture.
                ("listening", words) => {
                    let page = self.listening.borrow().clone();
                    let known = self.listening_fixture().is_some_and(|fixture| {
                        pages::listening::fixtures::request(&fixture, page.as_ref(), words)
                    });
                    if !known {
                        log::warn!("Proof run: no such request: {line}");
                    }
                }
                // The same for the Stats page
                // (`pages::stats::show::proof_request`).
                ("stats", words) => match self.stats_fixture() {
                    Some(fixture) => {
                        let page = self.stats.borrow().clone();
                        pages::stats::show::proof_request(&fixture, page.as_ref(), words);
                    }
                    None => log::warn!("Proof run: no Stats fixture"),
                },
                // The Developer page's fixture: its next load refused or
                // leaving binds unregistered, and, from the page's next
                // opening, the build's flavor and whether the copy takes
                // hotkeys; `developer-load` presses the open page's button;
                // `developer-idle` answers "idle" once the open page's engine
                // thread has run every job asked of it before (a load a click
                // queued is in the journal by then).
                ("developer-fail", words) if !words.is_empty() => {
                    if let Some(fixture) = self.developer_fixture() {
                        fixture.fail_next(&words.join(" "));
                    }
                }
                ("developer-unregistered", [count]) => {
                    if let (Some(fixture), Ok(count)) = (self.developer_fixture(), count.parse()) {
                        fixture.set_unregistered(count);
                    }
                }
                ("developer-hotkeys", [on]) => {
                    if let Some(fixture) = self.developer_fixture() {
                        fixture.set_hotkeys(*on == "on");
                    }
                }
                ("developer-flavor", [flavor]) => {
                    if let Some(fixture) = self.developer_fixture() {
                        fixture.set_dev(*flavor == "dev");
                    }
                }
                ("developer-load", []) => match self.developer.borrow().clone() {
                    Some(page) => page.load_production_defaults(),
                    None => log::warn!("Proof run: the Developer page is not open"),
                },
                ("developer-idle", []) => match self.developer.borrow().clone() {
                    Some(page) => {
                        page.wait_idle();
                        let _ = std::fs::write(path.with_file_name(ANSWER_FILE), "idle");
                    }
                    None => log::warn!("Proof run: the Developer page is not open"),
                },
                ("dialog", [kind]) => {
                    let dialog = match *kind {
                        "danger" => Dialog {
                            title: "Delete all history?".into(),
                            message: "This removes every dictation and note on this computer. It cannot be undone.".into(),
                            confirm: "Delete".into(),
                            cancel: "Cancel".into(),
                            danger: true,
                            start_on_cancel: false,
                            option: String::new(),
                        },
                        "info" => Dialog {
                            title: "Proof dialog".into(),
                            message: String::new(),
                            confirm: "Close".into(),
                            cancel: String::new(),
                            danger: false,
                            start_on_cancel: false,
                            option: String::new(),
                        },
                        _ => Dialog {
                            title: "Combine 2 dictations?".into(),
                            message: "Their text is joined in one new dictation; the two stay as they are.".into(),
                            confirm: "Combine".into(),
                            cancel: "Cancel".into(),
                            danger: false,
                            start_on_cancel: false,
                            option: String::new(),
                        },
                    };
                    let answer_file = path.with_file_name(ANSWER_FILE);
                    self.ask(
                        &dialog,
                        Box::new(move |yes| {
                            let _ = std::fs::write(
                                &answer_file,
                                if yes { "confirm" } else { "cancel" },
                            );
                        }),
                    );
                }
                // The memory proofs: the bytes the shell's own allocations
                // hold now (`heap`), beside the working set Windows reports.
                ("heap", []) => {
                    let _ = std::fs::write(
                        path.with_file_name(ANSWER_FILE),
                        crate::heap::live_bytes().to_string(),
                    );
                }
                // The round-trip proof's warm-up of the glyph cache
                // (`glyph_warm`), before its trips.
                ("glyphs", ["warm"]) => {
                    let _ =
                        std::fs::write(path.with_file_name(ANSWER_FILE), crate::glyph_warm::warm());
                }
                ("heap", ["detail"]) => {
                    let _ = std::fs::write(path.with_file_name(ANSWER_FILE), crate::heap::detail());
                }
                // The Models and language page's fixture
                // (`pages::models::fixtures`): a scene and the model in use
                // (`none` for none), read when the page next opens; the next
                // call of a command refused with a message; a call held or
                // let go (`models-hold download tiny.en`); `models-idle`
                // answers "idle" once the open page's own thread has run
                // every job asked of it before.
                ("models-scene", [scene, selected]) => match self.models_fixture() {
                    Some(fixture) => {
                        fixture.set_scene(scene, Some(*selected).filter(|s| *s != "none"))
                    }
                    None => log::warn!("Proof run: no Models and language fixture"),
                },
                ("models-fail", [command, message @ ..]) if !message.is_empty() => {
                    if let Some(fixture) = self.models_fixture() {
                        fixture.fail_next(command, &message.join(" "));
                    }
                }
                ("models-hold", name) if !name.is_empty() => {
                    if let Some(fixture) = self.models_fixture() {
                        fixture.hold(&name.join(" "));
                    }
                }
                ("models-release", name) if !name.is_empty() => {
                    if let Some(fixture) = self.models_fixture() {
                        fixture.release(&name.join(" "));
                    }
                }
                ("models-idle", []) => match self.models.borrow().clone() {
                    Some(page) => {
                        page.wait_idle();
                        let _ = std::fs::write(path.with_file_name(ANSWER_FILE), "idle");
                    }
                    None => log::warn!("Proof run: the Models and language page is not open"),
                },
                // The Microphone page's fixtures.
                (verb, words) if verb.starts_with("microphone") => {
                    if self.microphone_fixture.borrow().is_none() {
                        let _ = self.microphone_source();
                    }
                    let engine = self.microphone_fixture.borrow().clone();
                    let page = self.microphone.borrow().clone();
                    if !pages::microphone::fixtures::request(
                        engine.as_ref(),
                        page.as_ref(),
                        verb,
                        words,
                    ) {
                        log::warn!("Proof run: no such request: {line}");
                    }
                }
                _ => log::warn!("Proof run: no such request: {line}"),
            }
        }
    }
}

/// The window as a page reaches it: the frame's dialogs and its pages.
struct FramePageShell;

impl FramePageShell {
    fn ask(confirm: Confirm, danger: bool, start_on_cancel: bool, then: OnConfirm) {
        Self::ask_with(confirm, danger, start_on_cancel, String::new(), then);
    }

    fn ask_with(
        confirm: Confirm,
        danger: bool,
        start_on_cancel: bool,
        option: String,
        then: OnConfirm,
    ) {
        let dialog = Dialog {
            title: confirm.title,
            message: confirm.message,
            confirm: confirm.confirm,
            cancel: "Cancel".into(),
            danger,
            start_on_cancel,
            option,
        };
        let mut then = Some(then);
        with_frame(|inner| {
            if let Some(then) = then.take() {
                inner.ask_waiting(&dialog, then);
            }
        });
    }
}

impl PageShell for FramePageShell {
    fn confirm(&self, confirm: Confirm, danger: bool, then: OnConfirm) {
        Self::ask(confirm, danger, false, then);
    }

    fn confirm_carefully(&self, confirm: Confirm, then: OnConfirm) {
        Self::ask(confirm, false, true, then);
    }

    fn confirm_with(&self, confirm: Confirm, option: &str, then: OnConfirmWith) {
        let then: OnConfirm = Box::new(move |done| {
            let mut chosen = false;
            with_frame(|inner| {
                let window = inner.window.borrow();
                chosen = window.as_ref().is_some_and(|ui| ui.get_dialog_option());
            });
            then(chosen, done);
        });
        Self::ask_with(confirm, true, false, option.into(), then);
    }

    fn navigate(&self, page: Page) {
        with_frame(|inner| inner.navigate(page));
    }
}

/// What the window hears from winit before Slint does. Ctrl+K goes to the
/// settings search wherever the focus is, or when nothing in the window has
/// it (a removed entry, a window just clicked on), which Slint's key
/// handlers never hear; the window's own handler (`frame.slint`) covers
/// Slint's test platform. And the window coming to the front asks the
/// engine for an update check, as today's `focus` event does.
fn watch_window_events(ui: &ScribeWindow) {
    use slint::winit_030::winit::event::{ElementState, WindowEvent};
    use slint::winit_030::winit::keyboard::{Key, ModifiersState};
    use slint::winit_030::{EventResult, WinitWindowAccessor};
    let weak = ui.as_weak();
    let mut modifiers = ModifiersState::empty();
    ui.window().on_winit_window_event(move |_, event| {
        // The Hotkeys page names keys by their place and ends a recording
        // on a press elsewhere.
        pages::hotkeys::show::observe(event);
        if let Some(drag) = FileDrag::of(event) {
            with_frame(|inner| inner.file_drag(drag));
        }
        match event {
            WindowEvent::ModifiersChanged(changed) => modifiers = changed.state(),
            WindowEvent::Focused(true) => with_frame(|inner| {
                inner.focus_check();
                inner.follow_startup_switch();
            }),
            // While the Hotkeys page records, Ctrl+K is a key to record.
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !pages::hotkeys::show::recording()
                    && modifiers.control_key()
                    && !modifiers.alt_key()
                    && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("k") || c == "\u{b}") =>
            {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_focus_search();
                }
                return EventResult::PreventDefault;
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Sizes the window so what is seen of it is `w` by `h` logical pixels:
/// winit is given the invisible borders too (`win::frame_window`). Also
/// Appearance's window size presets.
pub fn set_seen_size(ui: &ScribeWindow, w: f32, h: f32) {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        let scale = ui.window().scale_factor();
        let dpi = (crate::win::scale(window) * 96.0).round() as u32;
        let (left, top, right, bottom) = crate::win::frame_insets(dpi);
        ui.window().set_size(slint::PhysicalSize::new(
            ((w * scale).round() as i32 + left + right) as u32,
            ((h * scale).round() as i32 + top + bottom) as u32,
        ));
        return;
    }
    ui.window().set_size(slint::LogicalSize::new(w, h));
}

/// Asks the window to close as Windows does (Alt+F4, the taskbar), so every
/// close goes through `on_close_requested`.
fn request_close(ui: &ScribeWindow) {
    if let Err(error) = ui
        .window()
        .dispatch_event_with_result(slint::platform::WindowEvent::CloseRequested)
    {
        log::warn!("The window could not be asked to close: {error}");
    }
}

fn logical(width: f32, height: f32) -> Option<(u32, u32)> {
    (width >= 1.0 && height >= 1.0).then(|| (width.round() as u32, height.round() as u32))
}

/// Brings the window to the front with the focus: the user asked for it.
/// On Windows through Win32 only: Slint must not learn that the window was
/// shown again, or its next show would activate it itself.
fn reveal(ui: &ScribeWindow) {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        crate::win::show_active(window);
        if !crate::win::is_foreground(window) {
            // Windows refuses the foreground to a process the user is not
            // working in: a second launch hands over from another process
            // (the Stage 3 proof saw the window open behind). winit's own
            // focus call takes it as the Tauri shell's `set_focus` does.
            use slint::winit_030::WinitWindowAccessor;
            ui.window()
                .with_winit_window(|window| window.focus_window());
            log::info!(
                "The main window asked for the foreground again; in front now: {}",
                crate::win::is_foreground(window)
            );
        }
        return;
    }
    if let Err(error) = ui.show() {
        log::warn!("The window could not be shown: {error}");
    }
}

/// Whether the window is on screen and the one the user is working in.
fn in_front(ui: &ScribeWindow) -> bool {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        return crate::win::is_visible(window) && crate::win::is_foreground(window);
    }
    ui.window().is_visible()
}

/// Where the window opens when the tray, a key or the engine asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// On this page, or as it is.
    Page(Option<Page>),
    /// On the Timeline with "Delete the last 10 minutes?", counted back from
    /// the moment it was asked for.
    DeleteLastMinutes {
        asked: chrono::DateTime<chrono::Utc>,
    },
    /// On the Listening page with its setup open.
    SetUpListening,
}

impl Way {
    /// What `route` means when it is asked for at `now`.
    pub fn of(route: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> Self {
        match route.unwrap_or(nav::DEFAULT_ROUTE) {
            DELETE_LAST_ROUTE => Way::DeleteLastMinutes { asked: now },
            SET_UP_ROUTE => Way::SetUpListening,
            page => Way::Page(nav::route_to_page(page)),
        }
    }
}

/// The window for the host: every call is carried out on the UI thread.
pub struct FramePort {
    size: Size,
}

impl WindowPort for FramePort {
    /// The user asked for the window (the tray, a hotkey): it comes to the
    /// front, on the route's page, or Home when none is named, as today's
    /// `open_dashboard` sends it. The time is taken here: the event loop may
    /// be busy, and the window takes a moment to open.
    fn open(&self, route: Option<&str>) -> Result<(), CommandError> {
        let way = Way::of(route, chrono::Utc::now());
        slint::invoke_from_event_loop(move || {
            with_frame(|inner| {
                if let Err(error) = inner.go(way) {
                    log::warn!("The main window could not be opened: {error}");
                }
            });
        })
        .map_err(|_| no_main_window())
    }

    /// A second launch: the window comes to the front on the page it shows.
    fn bring_forward(&self) -> Result<(), CommandError> {
        slint::invoke_from_event_loop(|| {
            with_frame(|inner| {
                if let Err(error) = inner.open(true, None) {
                    log::warn!("The main window could not be opened: {error}");
                }
            });
        })
        .map_err(|_| no_main_window())
    }

    fn toggle(&self) -> Result<(), CommandError> {
        slint::invoke_from_event_loop(|| {
            with_frame(|inner| {
                let front = inner.window.borrow().as_ref().is_some_and(in_front);
                if front {
                    inner.hide_to_tray();
                } else {
                    let home = nav::route_to_page(nav::DEFAULT_ROUTE);
                    if let Err(error) = inner.open(true, home) {
                        log::warn!("The main window could not be opened: {error}");
                    }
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
    fn a_route_leads_to_its_page_and_the_two_of_listening_further() {
        let now = chrono::DateTime::UNIX_EPOCH;
        for (route, way) in [
            (None, Way::Page(Some(Page::Home))),
            (Some("history"), Way::Page(Some(Page::History))),
            (Some("no such page"), Way::Page(None)),
            (
                Some(DELETE_LAST_ROUTE),
                Way::DeleteLastMinutes { asked: now },
            ),
            (Some(SET_UP_ROUTE), Way::SetUpListening),
        ] {
            assert_eq!(Way::of(route, now), way, "{route:?}");
        }
    }

    #[test]
    fn a_theme_setting_names_its_palette() {
        assert_eq!(theme_name("midnight"), ThemeName::Midnight);
        assert_eq!(theme_name("daylight"), ThemeName::Daylight);
        assert_eq!(theme_name("custom"), ThemeName::Custom);
        // Unknown or blank: the default, as today's `|| "midnight"`.
        assert_eq!(theme_name(""), ThemeName::Midnight);
        assert_eq!(theme_name("sepia"), ThemeName::Midnight);
    }

    #[test]
    fn a_custom_color_that_is_no_color_keeps_the_default() {
        let custom = CustomTheme {
            accent: "not a color".into(),
            ..CustomTheme::default()
        };
        let colors = custom_colors(&custom);
        let default = custom_colors(&CustomTheme::default());
        assert_eq!(colors.accent, default.accent);
        assert_eq!(
            colors.background,
            slint::Color::from_rgb_u8(0x0b, 0x0e, 0x14)
        );
    }

    #[test]
    fn start_is_offered_only_when_a_dictation_can_start() {
        assert_eq!(dictation_of("Idle"), (Dictation::Idle, true));
        assert_eq!(dictation_of("Error"), (Dictation::Idle, true));
        assert_eq!(dictation_of("Recording"), (Dictation::Recording, false));
        assert_eq!(dictation_of("Transcribing"), (Dictation::Idle, false));
    }

    #[test]
    fn the_text_stroke_is_whole_eighths_of_a_device_pixel() {
        for (scale, device) in [(1.0, 0.5), (1.25, 0.375), (1.5, 0.375), (2.0, 0.375)] {
            let stroke = text_stroke(scale);
            assert!((stroke * scale - device).abs() < 1e-6, "{scale}: {stroke}");
            assert_eq!((stroke * scale * 8.0).fract(), 0.0);
        }
    }

    #[test]
    fn every_page_has_an_icon() {
        for page in Page::ALL {
            assert_ne!(icon(page.icon()), IconName::None, "{}", page.label());
        }
    }

    #[test]
    fn the_settings_give_the_frames_look() {
        let settings = AppSettings {
            theme: "ocean".into(),
            developer_settings_enabled: true,
            minimize_to_tray: false,
            window_width: Some(1000),
            window_height: Some(700),
            window_size_logical: true,
            ..AppSettings::default()
        };
        let look = Look::from_settings(&settings);
        assert_eq!(look.theme, "ocean");
        assert!(look.developer && !look.minimize_to_tray);
        assert_eq!(look.saved_size, Some((1000.0, 700.0)));
        assert!(Look::default().minimize_to_tray);
    }
}
