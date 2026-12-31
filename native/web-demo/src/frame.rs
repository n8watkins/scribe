//! The frame around the pages, for a page: what the shell's `window.rs`
//! does on Windows (the sidebar, the settings search, the dialogs, the
//! theme, and building a page's controller when it opens and dropping it
//! when another opens), on the demo's sample engines. `window.rs` itself is
//! bound to the real engine and to Win32 (placement, the tray, focus), so
//! the demo runs its frame here; every page inside it is the shell's own
//! module, bound the way `window.rs` binds it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use scribe_core::events::CoreEvent;
use scribe_core::settings::{AppSettings, CustomTheme};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::nav::{self, Page};
use crate::pages::{
    appearance::AppearanceController,
    dictation_page::DictationController,
    general::GeneralController,
    history::{
        HistoryController,
        model::{Confirm, Tab, Zone},
        player::ClipPlayer,
        show::{OnConfirm, PageShell},
    },
    home::HomeController,
    hotkeys::HotkeysController,
    models::ModelsController,
    stats::StatsController,
    words::{WordsController, WordsWorker},
};
use crate::sample::Engines;
use crate::settings_search::{self, Entry};
use crate::ui::{
    CustomColors, DialogSpec, Dictation, IconName, NavEntry, NavGroup, PageKind, ScribeWindow,
    SearchHit, Theme, ThemeName,
};

/// The pages in the demo's sidebar, in the shell's order. The others are
/// left out (`docs/WEB-DEMO.md`): Timeline and Listening (still being
/// built, and they listen to the room), Transcribe a file (opens files),
/// Microphone (records), Local AI and GitHub backup (the network and a
/// sign-in), Assistants (other programs on the PC), Your data (the user's
/// files and folders), About (the release notes and diagnostics come from
/// the network and the PC), Developer.
pub const SHOWN: [Page; 9] = [
    Page::Home,
    Page::History,
    Page::Stats,
    Page::Dictation,
    Page::Words,
    Page::ModelsLanguage,
    Page::Hotkeys,
    Page::Appearance,
    Page::General,
];

/// The open page's controller (`window.rs` keeps one field a page).
enum Open {
    None,
    Home(HomeController),
    History(HistoryController),
    Stats(StatsController),
    Dictation(DictationController),
    Words(WordsController),
    Models(ModelsController),
    Hotkeys(HotkeysController),
    Appearance(AppearanceController),
    General(GeneralController),
}

pub struct Frame {
    pub ui: ScribeWindow,
    engines: Engines,
    page: Cell<Page>,
    landed_on: RefCell<String>,
    hits: RefCell<Vec<&'static Entry>>,
    open: RefCell<Open>,
    words_worker: WordsWorker,
    answer: RefCell<Option<Box<dyn FnOnce(bool)>>>,
    dialog: RefCell<DialogSpec>,
    dialog_waits: Cell<bool>,
    /// The tab History opens on next (the `notes` scene).
    history_tab: Cell<Tab>,
}

thread_local! {
    static FRAME: RefCell<Option<Rc<Frame>>> = const { RefCell::new(None) };
}

/// Runs `f` on the frame, if it exists.
pub fn with_frame(f: impl FnOnce(&Rc<Frame>)) {
    let frame = FRAME.with(|frame| frame.borrow().clone());
    if let Some(frame) = frame {
        f(&frame);
    }
}

impl Frame {
    pub fn new(engines: Engines) -> Result<Rc<Self>, slint::PlatformError> {
        let ui = ScribeWindow::new()?;
        let frame = Rc::new(Self {
            ui,
            engines,
            page: Cell::new(Page::Home),
            landed_on: RefCell::default(),
            hits: RefCell::default(),
            open: RefCell::new(Open::None),
            words_worker: WordsWorker::default(),
            answer: RefCell::new(None),
            dialog: RefCell::new(DialogSpec::default()),
            dialog_waits: Cell::new(false),
            history_tab: Cell::new(Tab::Dictations),
        });
        FRAME.with(|f| *f.borrow_mut() = Some(frame.clone()));
        frame.wire();
        frame.ui.set_dev(false);
        frame.ui.set_groups(nav_model());
        Ok(frame)
    }

    fn wire(self: &Rc<Self>) {
        let ui = &self.ui;
        ui.on_navigate(|index| {
            if let Some(page) = Page::from_index(index as usize) {
                with_frame(|frame| frame.navigate(page));
            }
        });
        ui.on_search(|query| with_frame(|frame| frame.search(&query)));
        ui.on_choose_hit(|index| {
            with_frame(|frame| {
                frame.choose_hit(index as usize);
                frame.ui.invoke_search_done();
            })
        });
        ui.on_start(|| crate::sample::with(crate::sample::Demo::dictate));
        ui.on_stop(|| crate::sample::with(crate::sample::Demo::stop));
        ui.on_discard(|| crate::sample::with(crate::sample::Demo::discard));
        ui.on_dialog_answered(|yes| with_frame(|frame| frame.answered(yes)));
        let weak = ui.as_weak();
        ui.on_resized(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                set_scale(&ui);
            }
        });
        // The title bar's buttons: a page has no window to close, move or
        // minimize, so they do nothing (`docs/WEB-DEMO.md`).
        ui.on_close_clicked(|| log::info!("On a PC this closes Scribe to the tray"));
        ui.on_title_pressed(|| {});
    }

    /// The settings' look: the theme and the custom colors.
    pub fn apply_settings(&self, settings: &AppSettings) {
        let theme = self.ui.global::<Theme>();
        theme.set_name(theme_name(&settings.theme));
        theme.set_custom(custom_colors(&settings.custom_theme));
    }

    /// The bundled font of the CI pictures (`ui/update/fonts.slint`): a
    /// browser has no Segoe UI.
    pub fn use_bundled_font(&self) {
        let t = self.ui.global::<Theme>();
        t.set_font_family("Inter".into());
        t.set_ascent(1984.0 / 2048.0);
        t.set_descent(494.0 / 2048.0);
        t.set_static_weights(false);
        t.set_mono_family("DejaVu Sans Mono".into());
        t.set_mono_ascent(1901.0 / 2048.0);
        t.set_mono_descent(483.0 / 2048.0);
    }

    pub fn engines(&self) -> &Engines {
        &self.engines
    }

    pub fn page(&self) -> Page {
        self.page.get()
    }

    /// What the title bar's Start button shows.
    pub fn show_dictation(&self, dictation: Dictation, can_start: bool) {
        self.ui.set_dictation(dictation);
        self.ui.set_can_start(can_start);
    }

    pub fn navigate(&self, page: Page) {
        if !SHOWN.contains(&page) {
            log::warn!("The {} page is not in the demo; staying put", page.label());
            return;
        }
        self.page.set(page);
        self.landed_on.borrow_mut().clear();
        self.show_page();
    }

    /// History, on its Notes or Dictations tab.
    pub fn open_history(&self, tab: Tab) {
        self.history_tab.set(tab);
        if let Open::History(history) = &*self.open.borrow() {
            history.set_tab(tab);
        }
        self.navigate(Page::History);
    }

    fn show_page(&self) {
        let page = self.page.get();
        let ui = &self.ui;
        ui.set_page(page.index() as i32);
        ui.set_page_title(page.label().into());
        ui.set_landed_on(self.landed_on.borrow().as_str().into());
        ui.set_page_kind(kind(page));
        self.sync_page();
        crate::sample::page_state("page", page.label());
    }

    /// The open page's controller exists while the page shows, and only
    /// then, as `window.rs` keeps it: built when the page opens, dropped
    /// when another opens.
    fn sync_page(&self) {
        let page = self.page.get();
        let same = matches!(
            (&*self.open.borrow(), page),
            (Open::Home(_), Page::Home)
                | (Open::History(_), Page::History)
                | (Open::Stats(_), Page::Stats)
                | (Open::Dictation(_), Page::Dictation)
                | (Open::Words(_), Page::Words)
                | (Open::Models(_), Page::ModelsLanguage)
                | (Open::Hotkeys(_), Page::Hotkeys)
                | (Open::Appearance(_), Page::Appearance)
                | (Open::General(_), Page::General)
        );
        if same {
            return;
        }
        self.close_page();
        let ui = &self.ui;
        let e = &self.engines;
        let open = match page {
            Page::Home => {
                // Home counts what Words holds now: a visitor's own words
                // and replacements (an import, an added row) included, as
                // the real engine's one store would.
                let info = e.words.info();
                let vocabulary = e.words.stored().vocabulary;
                e.home.edit(|state| {
                    state.replacements.rows = info.rows.len();
                    state.replacements.skipped = info.skipped_lines.len();
                    state.settings.vocabulary_prompt = vocabulary;
                });
                // No debounce: its waiting thread cannot run in a page, and
                // the demo's events come a few at a time.
                let controller =
                    HomeController::with(e.home.clone(), Zone::Local, std::time::Duration::ZERO);
                let navigate: Rc<dyn Fn(Page)> = Rc::new(|page| {
                    // After the click is handled, as `window.rs` does.
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        with_frame(|frame| frame.navigate(page))
                    });
                });
                crate::pages::home::show::bind(ui, &controller, navigate);
                controller.start();
                Open::Home(controller)
            }
            Page::History => {
                let player: Arc<dyn ClipPlayer> = Arc::new(NoAudio);
                let controller = HistoryController::new(e.history.clone(), player);
                // What the page shows, for the page's tests
                // (`data-history-records`, `data-history-first`).
                crate::pages::history::show::bind_with(ui, &controller, Rc::new(Shell), |view| {
                    crate::sample::page_state("historyRecords", &view.records);
                    let first = view.rows.first().map(|row| row.clamp_text.as_str());
                    crate::sample::page_state("historyFirst", first.unwrap_or(""));
                });
                controller.start();
                controller.set_tab(self.history_tab.get());
                Open::History(controller)
            }
            Page::Stats => {
                // No wait after an event, as Home.
                let controller =
                    StatsController::settling(e.stats.clone(), std::time::Duration::ZERO);
                crate::pages::stats::show::bind(ui, &controller);
                controller.refresh();
                Open::Stats(controller)
            }
            Page::Dictation => {
                let controller = DictationController::new(e.dictation.clone());
                crate::pages::dictation_page::show::bind(ui, &controller);
                controller.start();
                Open::Dictation(controller)
            }
            Page::Words => {
                let controller =
                    WordsController::keeping(e.words.clone(), self.words_worker.clone());
                crate::pages::words::show::bind(ui, &controller, Rc::new(Shell));
                controller.start();
                Open::Words(controller)
            }
            Page::ModelsLanguage => {
                let controller = ModelsController::new(e.models.clone(), false);
                crate::pages::models::show::bind(ui, &controller, Rc::new(Shell));
                controller.start();
                Open::Models(controller)
            }
            Page::Hotkeys => {
                let controller = HotkeysController::new(e.hotkeys.clone());
                crate::pages::hotkeys::show::bind(ui, &controller);
                controller.start();
                Open::Hotkeys(controller)
            }
            Page::Appearance => {
                let controller = AppearanceController::new(e.appearance.clone());
                crate::pages::appearance::show::bind(ui, &controller);
                controller.start();
                Open::Appearance(controller)
            }
            Page::General => {
                let controller = GeneralController::new(e.general.clone());
                crate::pages::general::show::bind(ui, &controller);
                controller.start();
                Open::General(controller)
            }
            _ => Open::None,
        };
        *self.open.borrow_mut() = open;
    }

    fn close_page(&self) {
        let open = std::mem::replace(&mut *self.open.borrow_mut(), Open::None);
        match open {
            Open::Home(_) => crate::pages::home::show::unbind(),
            Open::Stats(_) => crate::pages::stats::show::clear(&self.ui),
            Open::Models(_) => crate::pages::models::show::unbind(&self.ui),
            Open::Words(words) => words.close(),
            _ => {}
        }
    }

    /// An engine event reaches the open page, as the shell's state hands
    /// each event to the open pages (`window.rs`).
    pub fn on_event(&self, event: &CoreEvent) {
        // A page's own save may announce itself while its controller is
        // busy: the page hears it on the event loop's next turn.
        let open = match &*self.open.borrow() {
            Open::None => return,
            Open::Home(c) => Hear::Home(c.clone()),
            Open::History(c) => Hear::History(c.clone()),
            Open::Stats(c) => Hear::Stats(c.clone()),
            Open::Dictation(c) => Hear::Dictation(c.clone()),
            Open::Words(c) => Hear::Words(c.clone()),
            Open::Models(c) => Hear::Models(c.clone()),
            Open::Hotkeys(c) => Hear::Hotkeys(c.clone()),
            Open::Appearance(c) => Hear::Appearance(c.clone()),
            Open::General(c) => Hear::General(c.clone()),
        };
        match open {
            Hear::Home(c) => c.on_event(event),
            Hear::History(c) => c.on_event(event),
            Hear::Stats(c) => c.on_event(event),
            Hear::Dictation(c) => c.on_event(event),
            Hear::Words(c) => c.on_event(event),
            Hear::Models(c) => c.on_event(event),
            Hear::Hotkeys(c) => c.on_event(event),
            Hear::Appearance(c) => c.on_event(event),
            Hear::General(c) => c.on_event(event),
        }
    }

    fn search(&self, query: &str) {
        let hits: Vec<&'static Entry> = settings_search::search(query, false)
            .into_iter()
            .filter(|entry| SHOWN.contains(&entry.page))
            .collect();
        let model: Vec<SearchHit> = hits
            .iter()
            .map(|entry| SearchHit {
                label: entry.label.into(),
                page: entry.page.label().into(),
            })
            .collect();
        self.ui.set_hits(ModelRc::new(VecModel::from(model)));
        *self.hits.borrow_mut() = hits;
    }

    fn choose_hit(&self, index: usize) {
        let Some(entry) = self.hits.borrow().get(index).copied() else {
            return;
        };
        self.navigate(entry.page);
        *self.landed_on.borrow_mut() = entry.target().to_string();
        self.show_page();
    }

    fn ask(&self, spec: DialogSpec, answered: Box<dyn FnOnce(bool)>) {
        let previous = self.answer.borrow_mut().take();
        if let Some(previous) = previous {
            previous(false);
        }
        self.dialog_waits.set(false);
        *self.dialog.borrow_mut() = spec.clone();
        *self.answer.borrow_mut() = Some(answered);
        self.ui.set_dialog(spec);
        self.ui.set_dialog_open(true);
    }

    fn answered(&self, yes: bool) {
        if yes && self.dialog_waits.get() {
            let mut spec = self.dialog.borrow().clone();
            spec.busy = true;
            self.ui.set_dialog(spec);
        } else {
            self.dialog_waits.set(false);
            self.ui.set_dialog_open(false);
        }
        let answer = self.answer.borrow_mut().take();
        if let Some(answer) = answer {
            answer(yes);
        }
    }

    fn close_waiting_dialog(&self) {
        if self.dialog_waits.replace(false) {
            self.ui.set_dialog_open(false);
        }
    }

    /// Everything as it first showed: Home, no dialog, no search.
    pub fn reset(&self) {
        self.close_page();
        let previous = self.answer.borrow_mut().take();
        drop(previous);
        self.ui.set_dialog_open(false);
        self.ui.set_hits(ModelRc::default());
        self.history_tab.set(Tab::Dictations);
        self.page.set(Page::Home);
        self.landed_on.borrow_mut().clear();
        self.show_page();
    }
}

enum Hear {
    Home(HomeController),
    History(HistoryController),
    Stats(StatsController),
    Dictation(DictationController),
    Words(WordsController),
    Models(ModelsController),
    Hotkeys(HotkeysController),
    Appearance(AppearanceController),
    General(GeneralController),
}

/// What the pages ask of the window: a confirm dialog and another page.
struct Shell;

impl Shell {
    fn ask(confirm: Confirm, danger: bool, start_on_cancel: bool, then: OnConfirm) {
        let spec = DialogSpec {
            title: confirm.title.into(),
            message: confirm.message.into(),
            confirm: confirm.confirm.into(),
            cancel: "Cancel".into(),
            danger,
            start_on_cancel,
            busy: false,
            option: Default::default(),
        };
        with_frame(|frame| {
            frame.ask(
                spec,
                Box::new(move |yes| {
                    if yes {
                        then(Box::new(|| {
                            let _ = slint::invoke_from_event_loop(|| {
                                with_frame(|frame| frame.close_waiting_dialog())
                            });
                        }));
                    }
                }),
            );
            frame.dialog_waits.set(true);
        });
    }
}

impl PageShell for Shell {
    fn confirm(&self, confirm: Confirm, danger: bool, then: OnConfirm) {
        Self::ask(confirm, danger, false, then);
    }

    fn confirm_carefully(&self, confirm: Confirm, then: OnConfirm) {
        Self::ask(confirm, false, true, then);
    }

    fn navigate(&self, page: Page) {
        with_frame(|frame| frame.navigate(page));
    }
}

/// History's Play: the demo has no recordings to play. The page shows the
/// player's answer as it shows a clip that cannot play.
struct NoAudio;

impl ClipPlayer for NoAudio {
    fn play(&self, _wav: Vec<u8>, _finished: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        Err("The demo has no recordings to play. On a PC this plays the dictation's audio.".into())
    }

    fn stop(&self) {}
}

/// The sidebar: the shell's groups (`nav::groups`), holding only the pages
/// the demo runs; a group left empty goes.
fn nav_model() -> ModelRc<NavGroup> {
    let groups: Vec<NavGroup> = nav::groups(false)
        .into_iter()
        .filter_map(|group| {
            let entries: Vec<NavEntry> = group
                .pages
                .into_iter()
                .filter(|page| SHOWN.contains(page))
                .map(|page| NavEntry {
                    page: page.index() as i32,
                    label: page.label().into(),
                    icon: icon(page.icon()),
                })
                .collect();
            (!entries.is_empty()).then(|| NavGroup {
                title: group.title.to_uppercase().into(),
                entries: ModelRc::new(VecModel::from(entries)),
            })
        })
        .collect();
    ModelRc::new(VecModel::from(groups))
}

// What follows is `window.rs`'s, which the demo cannot compile in (see
// the module's head): the page kinds (`pages::kind`), the sidebar's icons,
// the theme by name, the custom colors and the scale.

fn kind(page: Page) -> PageKind {
    match page {
        Page::Home => PageKind::Home,
        Page::History => PageKind::History,
        Page::Timeline => PageKind::Timeline,
        Page::General => PageKind::General,
        Page::About => PageKind::About,
        Page::Words => PageKind::Words,
        Page::Appearance => PageKind::Appearance,
        Page::GitHubBackup => PageKind::GithubBackup,
        Page::Assistants => PageKind::Assistants,
        Page::TranscribeFile => PageKind::Transcribe,
        Page::Hotkeys => PageKind::Hotkeys,
        Page::Dictation => PageKind::Dictation,
        Page::ModelsLanguage => PageKind::Models,
        Page::YourData => PageKind::YourData,
        Page::Microphone => PageKind::Microphone,
        Page::Listening => PageKind::Listening,
        Page::Developer => PageKind::Developer,
        Page::LocalAi => PageKind::LocalAi,
        Page::Stats => PageKind::Stats,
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

fn custom_colors(custom: &CustomTheme) -> CustomColors {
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

pub fn set_scale(ui: &ScribeWindow) {
    let scale = ui.window().scale_factor();
    ui.set_device_scale(scale);
    ui.global::<Theme>().set_device_scale(scale);
}
