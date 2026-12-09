use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use scribe_core::{error::CommandError, events::CoreEvent, settings::AppSettings};

use super::AppearanceController;
use super::engine::{AppearanceEngine, AppearanceSettings, Change, CustomColor, PillColor};
use super::fixtures::FixtureAppearance;
use super::model::{
    AppearanceModel, CUSTOM_KEY, Field, THEMES, WINDOW_PRESETS, WindowJob, active_preset,
    active_theme, color_of, size_hint,
};
use crate::pages::settings_sync::pause::{Pause, stopped};

#[test]
fn every_change_names_stored_settings() {
    // The engine rejects a key that is not a setting, so each patch must
    // merge, and land where the page reads it back.
    let custom = scribe_core::settings::CustomTheme {
        accent: "#123456".into(),
        text_muted: "#654321".into(),
        ..Default::default()
    };
    let changes = [
        Change::Theme("ocean".into()),
        Change::Custom(CustomColor::Accent, "#123456".into()),
        Change::Custom(CustomColor::TextMuted, "#654321".into()),
        Change::Pill(PillColor::Normal, "#010203".into()),
        Change::Pill(PillColor::Note, "#040506".into()),
        Change::Pill(PillColor::Background, "#070809".into()),
    ];
    let mut settings = AppSettings::default();
    for change in &changes {
        settings = scribe_core::settings_store::merge_patch(&settings, &change.patch(&settings))
            .unwrap_or_else(|e| panic!("{}: {}", change.describe(), e.message));
    }
    let read = AppearanceSettings::from_settings(&settings);
    assert_eq!(read.theme, "ocean");
    // Each custom color keeps the others as stored.
    assert_eq!(read.custom, custom);
    assert_eq!(read.pill_normal, "#010203");
    assert_eq!(read.pill_note, "#040506");
    assert_eq!(read.pill_background, "#070809");
}

#[test]
fn the_cards_are_todays() {
    let keys: Vec<_> = THEMES.iter().map(|t| t.key).collect();
    assert_eq!(
        keys,
        [
            "midnight", "ocean", "slate", "emerald", "violet", "daylight"
        ]
    );
    assert_eq!(THEMES[5].name, "Pewter");
    // Every swatch is a color the window can draw.
    for theme in THEMES {
        for swatch in theme.swatches {
            assert!(crate::pill::hex_rgb(swatch).is_some(), "{swatch}");
        }
    }
    // An empty stored theme shows Midnight chosen; an unknown one, none.
    assert_eq!(active_theme(""), "midnight");
    assert_eq!(active_theme("sepia"), "sepia");
    let mut model = AppearanceModel::default();
    model.settings.theme = "sepia".into();
    assert!(THEMES.iter().all(|t| t.key != model.active()));
}

#[test]
fn a_color_is_six_hex_digits() {
    assert_eq!(color_of("#A1B2C3").as_deref(), Some("#a1b2c3"));
    assert_eq!(color_of("a1b2c3").as_deref(), Some("#a1b2c3"));
    assert_eq!(color_of(" #a1b2c3 ").as_deref(), Some("#a1b2c3"));
    for no in ["", "#", "#abc", "#a1b2c", "#a1b2c3d", "#g1b2c3", "red"] {
        assert_eq!(color_of(no), None, "{no}");
    }
}

#[test]
fn a_theme_pick_shows_at_once_and_the_cards_wait_while_it_saves() {
    let mut model = AppearanceModel::default();
    assert_eq!(model.active(), "midnight");
    let save = model.pick_theme("daylight").expect("a save");
    assert_eq!(model.active(), "daylight");
    assert_eq!(model.saving, 1);
    // The other cards wait; the chosen one does not.
    assert!(!model.card_enabled("ocean"));
    assert!(model.card_enabled("daylight"));
    assert!(model.pick_theme("ocean").is_none());
    // Another window's change does not undo the running save.
    model.follow(AppearanceSettings {
        pill_note: "#000003".into(),
        ..AppearanceSettings::default()
    });
    assert_eq!(model.active(), "daylight");
    // The engine announces the save before it answers; with the other
    // window's change, as it was stored first.
    let stored = model.settings.with(&save.change);
    let mut announced = stored.clone();
    announced.pill_note = "#000003".into();
    model.follow(announced.clone());
    assert_eq!(model.active(), "daylight");
    model.saved(save, Ok(stored));
    assert_eq!(model.saving, 0);
    assert_eq!(model.settings, announced, "the last event heard is stored");
    assert!(model.card_enabled("ocean"));
    // The chosen card again saves nothing.
    assert!(model.pick_theme("daylight").is_none());
    assert!(!model.custom_active());
    model.pick_theme(CUSTOM_KEY).unwrap();
    assert!(model.custom_active());
}

#[test]
fn a_read_older_than_an_event_is_not_shown() {
    let mut model = AppearanceModel::default();
    let asked = model.heard();
    model.follow(AppearanceSettings {
        theme: "ocean".into(),
        ..AppearanceSettings::default()
    });
    // The read was asked for before the event: it is older.
    model.loaded(AppearanceSettings::default(), asked);
    assert_eq!(model.active(), "ocean");
    // A read asked for after the last event is shown.
    model.loaded(
        AppearanceSettings {
            theme: "slate".into(),
            ..AppearanceSettings::default()
        },
        model.heard(),
    );
    assert_eq!(model.active(), "slate");
}

#[test]
fn a_refused_save_puts_the_value_back_and_says_why_until_the_next_save() {
    let mut model = AppearanceModel::default();
    let save = model.pick_theme("violet").unwrap();
    model.saved(
        save,
        Err(CommandError::new("db", "The settings could not be saved.")),
    );
    assert_eq!(model.active(), "midnight");
    assert_eq!(
        model.error.as_deref(),
        Some("The settings could not be saved.")
    );
    // Refresh keeps it (today's `refresh` leaves `saveError`).
    model.loaded(AppearanceSettings::default(), model.heard());
    assert!(model.error.is_some());
    // A refused color goes back too.
    let field = Field::Pill(PillColor::Note);
    let before = model.field(field).text;
    let save = model.edit(field, "#ff0000").unwrap();
    assert!(model.error.is_none(), "the next save clears the line");
    model.saved(save, Err(CommandError::new("db", "No.")));
    assert_eq!(model.settings.pill_note, before);
    assert_eq!(model.field(field).text, before);
}

#[test]
fn a_color_field_saves_what_it_is_typed_once_it_is_a_color() {
    let mut model = AppearanceModel::default();
    let field = Field::Custom(CustomColor::Accent);
    let stored = model.settings.custom.accent.clone();
    // Half typed: shown as typed, marked, not saved.
    assert!(model.edit(field, "#12").is_none());
    let view = model.field(field);
    assert_eq!(view.text, "#12");
    assert!(view.invalid);
    assert_eq!(model.settings.custom.accent, stored);
    // Six digits: saved in lower case with the other four colors as they
    // were, and the text stays as typed.
    let save = model.edit(field, "#12AB34").expect("a save");
    assert_eq!(
        save.change,
        Change::Custom(CustomColor::Accent, "#12ab34".into())
    );
    assert_eq!(model.settings.custom.accent, "#12ab34");
    let view = model.field(field);
    assert_eq!(view.text, "#12AB34");
    assert!(!view.invalid);
    let stored = model.settings.clone();
    model.saved(save, Ok(stored));
    assert_eq!(model.field(field).text, "#12AB34");
    // A swatch replaces the typed text.
    let save = model.pick_color(field, "#38bdf8".into()).expect("a save");
    assert_eq!(model.field(field).text, "#38bdf8");
    let stored = model.settings.clone();
    model.saved(save, Ok(stored));
    // Another window's color replaces a half-typed code that no longer
    // matches it.
    assert!(model.edit(field, "#ff").is_none());
    let mut elsewhere = model.settings.clone();
    elsewhere.custom.accent = "#000001".into();
    model.follow(elsewhere);
    // A half-typed code is no color, so it stays where the user left it.
    assert_eq!(model.field(field).text, "#ff");
    let save = model.edit(field, "#ABCDEF").unwrap();
    let stored = model.settings.clone();
    model.saved(save, Ok(stored));
    assert_eq!(model.field(field).text, "#ABCDEF");
    let mut elsewhere = model.settings.clone();
    elsewhere.custom.accent = "#000002".into();
    model.follow(elsewhere);
    assert_eq!(model.field(field).text, "#000002");
}

#[test]
fn color_saves_queue_and_the_last_answer_settles_them() {
    let mut model = AppearanceModel::default();
    let first = model
        .edit(Field::Pill(PillColor::Normal), "#111111")
        .unwrap();
    let second = model
        .edit(Field::Pill(PillColor::Background), "#222222")
        .unwrap();
    assert_eq!(model.saving, 2);
    // The first answer knows only its own change: the second stays shown.
    let first_stored = AppearanceSettings {
        pill_normal: "#111111".into(),
        ..AppearanceSettings::default()
    };
    model.saved(first, Ok(first_stored));
    assert_eq!(model.settings.pill_background, "#222222");
    let both = AppearanceSettings {
        pill_normal: "#111111".into(),
        pill_background: "#222222".into(),
        ..AppearanceSettings::default()
    };
    model.saved(second, Ok(both.clone()));
    assert_eq!(model.saving, 0);
    assert_eq!(model.settings, both);
}

#[test]
fn the_window_size_card_follows_the_window() {
    assert_eq!(
        size_hint((1120, 760)),
        "The size Scribe opens at. Now 1120 x 760."
    );
    assert_eq!(active_preset((1120, 760)).map(|p| p.id), Some("standard"));
    assert_eq!(active_preset((1122, 758)).map(|p| p.id), Some("standard"));
    assert_eq!(active_preset((1123, 760)), None);
    assert_eq!(active_preset((961, 661)).map(|p| p.id), Some("compact"));
    assert_eq!(active_preset((1320, 880)).map(|p| p.id), Some("large"));
    assert_eq!(
        WINDOW_PRESETS.map(|p| (p.label, p.width, p.height)),
        [
            ("Compact", 960, 660),
            ("Standard", 1120, 760),
            ("Large", 1320, 880)
        ]
    );

    let mut model = AppearanceModel::default();
    model.resized((1120, 760));
    // At a preset there is nothing to keep.
    assert!(!model.keep_enabled());
    assert!(!model.keep());
    model.resized((1000, 700));
    assert!(model.keep_enabled());
    assert!(model.keep());
    assert_eq!(model.window_job, Some(WindowJob::Current));
    // While it saves the presets and the button wait.
    assert!(model.preset("large").is_none());
    assert!(!model.keep_enabled());
    model.window_saved(Err(CommandError::new(
        "window_size_unavailable",
        "Could not read the window size.",
    )));
    assert_eq!(model.window_job, None);
    assert_eq!(
        model.window_error.as_deref(),
        Some("Could not read the window size.")
    );
    // The next try clears it.
    let preset = model.preset("large").expect("the preset");
    assert_eq!((preset.width, preset.height), (1320, 880));
    assert!(model.window_error.is_none());
    model.window_saved(Ok(()));
    assert!(model.preset("nothing").is_none());
}

#[test]
fn the_controller_saves_through_the_engine_and_follows_its_events() {
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let events = heard.clone();
    let engine = Arc::new(FixtureAppearance::new(None).with_emit(move |event| {
        if let CoreEvent::SettingsChanged(settings) = event {
            events.lock().unwrap().push(settings.theme.clone());
        }
    }));
    let page = AppearanceController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert_eq!(page.model().active(), "midnight");

    page.pick_theme("emerald");
    page.wait_idle();
    assert_eq!(engine.stored().theme, "emerald");
    assert_eq!(page.model().active(), "emerald");
    // The save is announced, as the real engine announces it, so the window
    // repaints.
    assert_eq!(heard.lock().unwrap().as_slice(), ["emerald"]);
    assert!(engine.calls().contains(&"set theme=emerald".to_string()));

    page.edit(Field::Custom(CustomColor::Background), "#1A1410");
    page.wait_idle();
    assert_eq!(engine.stored().custom_theme.background, "#1a1410");

    page.pick_color(Field::Pill(PillColor::Note), "#a78bfa".into());
    page.wait_idle();
    assert_eq!(engine.stored().pill_color_note, "#a78bfa");

    engine.fail_next("The settings could not be saved.");
    page.pick_theme("slate");
    page.wait_idle();
    assert_eq!(page.model().active(), "emerald");
    assert_eq!(
        page.model().error.as_deref(),
        Some("The settings could not be saved.")
    );

    page.resized((1000, 700));
    page.keep_size();
    page.wait_idle();
    assert!(engine.calls().contains(&"window-size 1000x700".to_string()));
    let stored = engine.stored();
    assert_eq!(
        (
            stored.window_width,
            stored.window_height,
            stored.window_size_logical
        ),
        (Some(1000), Some(700), true)
    );
    let preset = page.preset("compact").unwrap();
    page.save_window_size((preset.width, preset.height));
    page.wait_idle();
    assert_eq!(engine.stored().window_width, Some(960));
    assert_eq!(page.model().window_job, None);

    let settings = AppSettings {
        theme: "violet".into(),
        ..AppSettings::default()
    };
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(page.model().active(), "violet");
}

#[test]
fn a_preset_saves_the_size_the_window_got() {
    let mut model = AppearanceModel::default();
    model.resized((1000, 700));
    // No preset waiting: a resize saves nothing.
    assert_eq!(model.resized((1010, 700)), None);
    // Large on a screen too small for it: Windows gives the window less,
    // and that is what is saved, not 1320 x 880.
    model.preset("large").unwrap();
    assert_eq!(model.resized((1280, 845)), Some((1280, 845)));
    // Saved once.
    assert_eq!(model.resize_arrived(), None);
    model.window_saved(Ok(()));
    // A preset the window is already at sends no resize: its size now is
    // saved when the wait is over.
    model.resized((1120, 760));
    model.preset("standard").unwrap();
    assert_eq!(model.resize_arrived(), Some((1120, 760)));
    assert_eq!(model.resized((1120, 760)), None);
}

#[test]
fn the_controller_saves_the_size_a_clamped_window_got() {
    let engine = Arc::new(FixtureAppearance::new(None));
    let page = AppearanceController::new(engine.clone());
    page.resized((1000, 700));
    // Large asked of a window on a 1920 x 1080 screen at 150 percent: the
    // screen holds 1280 x 720 logical pixels, and Windows gives the window
    // that, not 1320 x 880; the window reports its real size.
    let preset = page.preset("large").unwrap();
    assert_eq!((preset.width, preset.height), (1320, 880));
    page.wait_idle();
    assert!(
        !engine.calls().iter().any(|c| c.starts_with("window-size")),
        "nothing is saved before the window says what it got"
    );
    page.resized((1280, 720));
    page.wait_idle();
    assert_eq!(engine.calls().last().map(String::as_str), Some("settings"));
    assert!(engine.calls().contains(&"window-size 1280x720".to_string()));
    assert!(!engine.calls().contains(&"window-size 1320x880".to_string()));
    let stored = engine.stored();
    assert_eq!(
        (stored.window_width, stored.window_height),
        (Some(1280), Some(720))
    );
    // The wait running out after the resize saves nothing more.
    page.resize_settled();
    page.wait_idle();
    let saves = engine
        .calls()
        .iter()
        .filter(|c| c.starts_with("window-size"))
        .count();
    assert_eq!(saves, 1);
}

#[test]
fn a_half_typed_code_goes_with_its_palette() {
    let mut model = AppearanceModel::default();
    let field = Field::Custom(CustomColor::Surface);
    let stored = model.settings.custom.surface.clone();
    assert!(model.edit(field, "#12").is_none());
    assert_eq!(model.field(field).text, "#12");
    model.drop_draft(field);
    let view = model.field(field);
    assert_eq!(view.text, stored);
    assert!(!view.invalid);
}

/// An engine that holds every save until it is let go, to queue saves
/// behind the first.
struct Held {
    inner: FixtureAppearance,
    gate: Mutex<Option<mpsc::Receiver<()>>>,
}

impl AppearanceEngine for Held {
    fn settings(&self) -> Result<AppearanceSettings, CommandError> {
        self.inner.settings()
    }
    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError> {
        if let Some(gate) = self.gate.lock().unwrap().take() {
            let _ = gate.recv_timeout(Duration::from_secs(10));
        }
        self.inner.change(change)
    }
    fn save_window_size(&self, size: (u32, u32)) -> Result<(), CommandError> {
        self.inner.save_window_size(size)
    }
}

#[test]
fn saves_queued_when_the_page_closes_still_reach_the_engine() {
    let (open, gate) = mpsc::channel();
    let engine = Arc::new(Held {
        inner: FixtureAppearance::new(None),
        gate: Mutex::new(Some(gate)),
    });
    let page = AppearanceController::new(engine.clone());
    page.pick_theme("ocean");
    page.edit(Field::Pill(PillColor::Note), "#010203");
    page.pick_color(Field::Custom(CustomColor::Accent), "#a78bfa".into());
    page.resized((1000, 700));
    page.keep_size();
    // The page closes while the first save is held and the rest wait.
    drop(page);
    open.send(()).unwrap();
    let mut calls = Vec::new();
    for _ in 0..200 {
        // The reads after a save do not count.
        calls = engine.inner.calls();
        calls.retain(|c| c != "settings");
        if calls.len() >= 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        calls,
        [
            "set theme=ocean",
            "set pillColorNote=#010203",
            "set customTheme=#0b0e14 #151a23 #a78bfa #f1f5f9 #94a3b8",
            "window-size 1000x700",
        ]
    );
    let stored = engine.inner.stored();
    assert_eq!(stored.theme, "ocean");
    assert_eq!(stored.custom_theme.accent, "#a78bfa");
    assert_eq!(stored.window_width, Some(1000));
}

/// The fixture engine, announcing its saves to the page as the host does,
/// that can stop once after a read or a settings save: it has its answer
/// (the stored settings as they were then) and waits before handing it
/// back, so another window can save in between, as it can on a busy PC.
struct Paused {
    inner: FixtureAppearance,
    after_read: Pause,
    after_change: Pause,
}

impl Paused {
    /// The page on a paused engine; every save, the page's and another
    /// window's, reaches the page as the engine's event.
    fn page() -> (Arc<Paused>, AppearanceController) {
        let page: Arc<Mutex<Option<super::WeakAppearance>>> = Arc::default();
        let listener = page.clone();
        let engine = Arc::new(Paused {
            inner: FixtureAppearance::new(None).with_emit(move |event| {
                let open = listener.lock().unwrap().as_ref().and_then(|p| p.upgrade());
                if let Some(open) = open {
                    open.on_event(event);
                }
            }),
            after_read: Pause::default(),
            after_change: Pause::default(),
        });
        let controller = AppearanceController::new(engine.clone());
        *page.lock().unwrap() = Some(controller.downgrade());
        (engine, controller)
    }

    /// Another window saves `theme` and a custom accent.
    fn other_window_saves(&self, theme: &str, accent: &str) {
        let mut settings = self.inner.stored();
        settings.theme = theme.into();
        settings.custom_theme.accent = accent.into();
        self.inner.save_elsewhere(settings);
    }
}

impl AppearanceEngine for Paused {
    fn settings(&self) -> Result<AppearanceSettings, CommandError> {
        let read = self.inner.settings();
        self.after_read.here();
        read
    }
    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError> {
        let answer = self.inner.change(change);
        self.after_change.here();
        answer
    }
    fn save_window_size(&self, size: (u32, u32)) -> Result<(), CommandError> {
        self.inner.save_window_size(size)
    }
}

/// The window size save reads the settings again after it saved (today's
/// card refreshes): another window's save landing between that read and
/// its answer must not be undone by the older read.
#[test]
fn a_window_size_saves_late_read_does_not_undo_another_windows_change() {
    let (engine, page) = Paused::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_read.arm();
    page.resized((1000, 700));
    page.keep_size();
    stopped(&stop);
    engine.other_window_saves("emerald", "#00ff00");
    assert_eq!(page.model().active(), "emerald", "the event is followed");
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().window_job, None);
    assert_eq!(engine.inner.stored().theme, "emerald");
    assert_eq!(page.model().active(), "emerald", "the older read lost");
    assert_eq!(page.model().settings.custom.accent, "#00ff00");
}

/// The same for the read when the page opens and for Refresh.
#[test]
fn a_late_read_does_not_undo_another_windows_change() {
    let (engine, page) = Paused::page();
    let (stop, go) = engine.after_read.arm();
    page.start();
    stopped(&stop);
    engine.other_window_saves("violet", "#00ff00");
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().active(), "violet");
    // With no other save in between, the read is shown.
    engine.inner.set_settings(AppSettings {
        theme: "ocean".into(),
        ..AppSettings::default()
    });
    page.start();
    page.wait_idle();
    assert_eq!(page.model().active(), "ocean");
}

/// A theme saved here while another window saves its own colors: the
/// theme's answer was read before the other window's save, and showing it
/// would put the other window's accent back to the old one, which the next
/// custom color saved here would then store, losing the other window's
/// change.
#[test]
fn a_saves_older_answer_does_not_undo_another_windows_change() {
    let (engine, page) = Paused::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_change.arm();
    page.pick_theme("slate");
    stopped(&stop);
    // Another window saves a custom accent after this page's theme save.
    let mut settings = engine.inner.stored();
    settings.custom_theme.accent = "#00ff00".into();
    engine.inner.save_elsewhere(settings);
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().saving, 0);
    assert_eq!(page.model().active(), "slate");
    assert_eq!(page.model().settings.custom.accent, "#00ff00");
    // The next custom color saved here keeps the other window's accent.
    page.pick_color(Field::Custom(CustomColor::Background), "#101010".into());
    page.wait_idle();
    let stored = engine.inner.stored();
    assert_eq!(stored.custom_theme.background, "#101010");
    assert_eq!(stored.custom_theme.accent, "#00ff00");
}

/// A theme picked before the page's first read lands drops that read; when
/// the save is then refused and no event came, the page reads again rather
/// than keep showing the defaults.
#[test]
fn a_refused_save_reads_again_when_it_dropped_the_first_read() {
    let (engine, page) = Paused::page();
    engine.inner.set_settings(AppSettings {
        theme: "violet".into(),
        ..AppSettings::default()
    });
    let (stop, go) = engine.after_read.arm();
    page.start();
    stopped(&stop);
    // Picked on the defaults the page shows before its read.
    page.pick_theme("ocean");
    engine.inner.fail_next("The settings could not be saved.");
    go.send(()).unwrap();
    page.wait_idle();
    page.wait_idle();
    assert_eq!(engine.inner.stored().theme, "violet");
    assert_eq!(page.model().active(), "violet", "the stored theme");
    assert_eq!(
        page.model().error.as_deref(),
        Some("The settings could not be saved.")
    );
}

/// A second custom color picked while the first one's save is out, with
/// another window saving its own accent in between: the second save keeps
/// that accent, not the five colors as this page last saw them.
#[test]
fn a_custom_color_saved_during_another_keeps_another_windows_colors() {
    let (engine, page) = Paused::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_change.arm();
    page.pick_color(Field::Custom(CustomColor::Background), "#101010".into());
    stopped(&stop);
    let mut settings = engine.inner.stored();
    settings.custom_theme.accent = "#00ff00".into();
    engine.inner.save_elsewhere(settings);
    // Picked while the first save is still out.
    page.pick_color(Field::Custom(CustomColor::Surface), "#202020".into());
    go.send(()).unwrap();
    page.wait_idle();
    let stored = engine.inner.stored().custom_theme;
    assert_eq!(stored.background, "#101010");
    assert_eq!(stored.surface, "#202020");
    assert_eq!(stored.accent, "#00ff00", "the other window's accent");
    assert_eq!(page.model().settings.custom, stored);
}
