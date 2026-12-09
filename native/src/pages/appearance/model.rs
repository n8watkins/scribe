//! What the Appearance page shows, decided as today's window decides it,
//! with no toolkit in it: the theme cards and the custom theme's five
//! colors (`ThemesView`, `app/src/views/Themes.tsx`), the pill's three
//! colors (`PillColorSettings`, `views/Settings.tsx`) and the window size
//! presets (`WindowSizeSettings`, `views/DataPrivacy.tsx`), and how a
//! change is saved (`updateSettings` in `app/src/App.tsx`): it shows at
//! once, the theme cards wait while a save runs, the stored settings come
//! back, and a refused save puts the old value back and says why on the
//! error line (today's `saveError`, with its Refresh).

use scribe_core::error::CommandError;
use scribe_core::settings::CustomTheme;

use super::engine::{AppearanceSettings, Change, CustomColor, PillColor};
use crate::pages::settings_sync::SettingsSync;

/// A theme card (`THEMES` in `Themes.tsx`): its stored key, its name, a
/// line about it and its five swatches, copied from today's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeOption {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub swatches: [&'static str; 5],
}

/// The six preset themes, in today's order; Custom follows them.
pub const THEMES: [ThemeOption; 6] = [
    ThemeOption {
        key: "midnight",
        name: "Midnight",
        description: "Deep navy, cyan accent",
        swatches: ["#070b14", "#0d1320", "#22d3ee", "#38bdf8", "#f8fafc"],
    },
    ThemeOption {
        key: "ocean",
        name: "Ocean",
        description: "Deep teal, sky-blue accent",
        swatches: ["#04141c", "#0a2230", "#2dd4bf", "#38bdf8", "#ecfeff"],
    },
    ThemeOption {
        key: "slate",
        name: "Slate",
        description: "Graphite, indigo accent",
        swatches: ["#0b0e14", "#151a23", "#818cf8", "#a5b4fc", "#f1f5f9"],
    },
    ThemeOption {
        key: "emerald",
        name: "Emerald",
        description: "Forest, green accent",
        swatches: ["#05140d", "#0a2117", "#10b981", "#34d399", "#ecfdf5"],
    },
    ThemeOption {
        key: "violet",
        name: "Violet",
        description: "Plum, purple accent",
        swatches: ["#0c0a1a", "#181233", "#a78bfa", "#c084fc", "#f5f3ff"],
    },
    ThemeOption {
        key: "daylight",
        name: "Pewter",
        description: "Light, soft gray",
        swatches: ["#d6dadf", "#e8ebef", "#075985", "#0c4a6e", "#1f2937"],
    },
];

/// The custom theme's key, name and line.
pub const CUSTOM_KEY: &str = "custom";
pub const CUSTOM_NAME: &str = "Custom";
pub const CUSTOM_DESCRIPTION: &str = "Your own colors";

/// The custom card's swatches: the user's five colors, as today's.
pub fn custom_swatches(custom: &CustomTheme) -> [String; 5] {
    [
        custom.background.clone(),
        custom.surface.clone(),
        custom.accent.clone(),
        custom.text.clone(),
        custom.text_muted.clone(),
    ]
}

/// The card that shows as chosen: the stored key, or Midnight when none is
/// stored (today's `settings.theme || "midnight"`). An unknown key marks no
/// card, as today.
pub fn active_theme(stored: &str) -> &str {
    if stored.is_empty() {
        "midnight"
    } else {
        stored
    }
}

/// A window size preset (`WINDOW_PRESETS` in `DataPrivacy.tsx`), in logical
/// pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
}

pub const WINDOW_PRESETS: [WindowPreset; 3] = [
    WindowPreset {
        id: "compact",
        label: "Compact",
        width: 960,
        height: 660,
    },
    WindowPreset {
        id: "standard",
        label: "Standard",
        width: 1120,
        height: 760,
    },
    WindowPreset {
        id: "large",
        label: "Large",
        width: 1320,
        height: 880,
    },
];

/// The preset the window is at, within 2 px each way, as today's.
pub fn active_preset(size: (u32, u32)) -> Option<WindowPreset> {
    WINDOW_PRESETS
        .into_iter()
        .find(|p| p.width.abs_diff(size.0) <= 2 && p.height.abs_diff(size.1) <= 2)
}

/// The line over the presets.
pub fn size_hint(size: (u32, u32)) -> String {
    format!("The size Scribe opens at. Now {} x {}.", size.0, size.1)
}

/// What a color field's text stores: `#rrggbb` in lower case, from six hex
/// digits with or without the `#` (today's color input gives lower case).
/// Anything else is no color yet, and is not saved.
pub fn color_of(text: &str) -> Option<String> {
    let digits = text.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    (digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", digits.to_ascii_lowercase()))
}

/// Today's `commandErrorMessage` for a save: the message, or the code when
/// there is none.
pub fn error_text(error: &CommandError) -> String {
    if error.message.is_empty() {
        error.code.clone()
    } else {
        error.message.clone()
    }
}

/// A color field of the page: one of the custom theme's five or the pill's
/// three.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Custom(CustomColor),
    Pill(PillColor),
}

impl Field {
    pub const ALL: [Field; 8] = [
        Field::Custom(CustomColor::Background),
        Field::Custom(CustomColor::Surface),
        Field::Custom(CustomColor::Accent),
        Field::Custom(CustomColor::Text),
        Field::Custom(CustomColor::TextMuted),
        Field::Pill(PillColor::Normal),
        Field::Pill(PillColor::Note),
        Field::Pill(PillColor::Background),
    ];

    fn index(self) -> usize {
        Field::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    /// The stored color.
    pub fn stored(self, settings: &AppearanceSettings) -> &str {
        match self {
            Field::Custom(color) => color.get(&settings.custom),
            Field::Pill(color) => settings.pill(color),
        }
    }

    /// The change that stores `value` in this field.
    pub fn change(self, settings: &AppearanceSettings, value: String) -> Change {
        match self {
            Field::Custom(color) => {
                let mut custom = settings.custom.clone();
                color.set(&mut custom, value);
                Change::Custom(custom)
            }
            Field::Pill(color) => Change::Pill(color, value),
        }
    }
}

/// What a color field shows: its text, and whether that text is no color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldView {
    pub text: String,
    pub invalid: bool,
}

/// A save on its way: what it changes and what to put back if it is
/// refused (today's `previousValues`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub change: Change,
    pub undo: Change,
}

/// What the "Window size" card is doing (today's `saving`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowJob {
    Preset(&'static str),
    Current,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppearanceModel {
    pub settings: AppearanceSettings,
    /// Saves running (`savingSettings`): the theme cards wait while there
    /// is one. The color fields keep taking input; their saves run in
    /// order.
    pub saving: usize,
    /// The last save's refusal; it stays until the next save starts, as
    /// today's `saveError` does.
    pub error: Option<String>,
    /// What each color field holds while it is not the stored color (a
    /// code half typed), by `Field::index`.
    drafts: [Option<String>; 8],
    /// The window's size now, in logical pixels (`innerWidth`,
    /// `innerHeight`).
    pub size: (u32, u32),
    pub window_job: Option<WindowJob>,
    /// A preset was given to the window and its resize has not arrived:
    /// the size saved is the one the window reports next, which Windows
    /// may have made smaller than the preset.
    awaiting_resize: bool,
    /// The "Window size" card's own error (`dataError`), with Refresh.
    pub window_error: Option<String>,
    /// The settings events heard (`pages::settings_sync`): an older answer
    /// or read does not undo another window's save.
    sync: SettingsSync<AppearanceSettings>,
}

impl Default for AppearanceModel {
    fn default() -> Self {
        Self {
            settings: AppearanceSettings::default(),
            saving: 0,
            error: None,
            drafts: Default::default(),
            size: (1120, 760),
            window_job: None,
            awaiting_resize: false,
            window_error: None,
            sync: SettingsSync::default(),
        }
    }
}

impl AppearanceModel {
    /// The chosen card's key.
    pub fn active(&self) -> &str {
        active_theme(&self.settings.theme)
    }

    pub fn custom_active(&self) -> bool {
        self.active() == CUSTOM_KEY
    }

    /// A theme card waits while a save runs, unless it is the chosen one.
    pub fn card_enabled(&self, key: &str) -> bool {
        self.saving == 0 || key == self.active()
    }

    pub fn field(&self, field: Field) -> FieldView {
        match &self.drafts[field.index()] {
            Some(text) => FieldView {
                invalid: color_of(text).is_none(),
                text: text.clone(),
            },
            None => FieldView {
                text: field.stored(&self.settings).to_string(),
                invalid: false,
            },
        }
    }

    /// The change to save for `change`, shown at once, or `None` when it
    /// changes nothing (today sends only what changed).
    fn start(&mut self, change: Change) -> Option<Save> {
        let next = self.settings.with(&change);
        if next == self.settings {
            return None;
        }
        let undo = match &change {
            Change::Theme(_) => Change::Theme(self.settings.theme.clone()),
            Change::Custom(_) => Change::Custom(self.settings.custom.clone()),
            Change::Pill(color, _) => Change::Pill(*color, self.settings.pill(*color).to_string()),
        };
        self.error = None;
        if self.saving == 0 {
            self.sync.save_started();
        }
        self.saving += 1;
        self.settings = next;
        Some(Save { change, undo })
    }

    /// A theme card was clicked.
    pub fn pick_theme(&mut self, key: &str) -> Option<Save> {
        if !self.card_enabled(key) {
            return None;
        }
        self.start(Change::Theme(key.to_string()))
    }

    /// A color field's text changed: kept as typed, and saved once it is a
    /// color.
    pub fn edit(&mut self, field: Field, text: &str) -> Option<Save> {
        self.drafts[field.index()] = Some(text.to_string());
        let value = color_of(text)?;
        let change = field.change(&self.settings, value);
        self.start(change)
    }

    /// A swatch of a color field's palette was picked.
    pub fn pick_color(&mut self, field: Field, value: String) -> Option<Save> {
        self.drafts[field.index()] = None;
        let change = field.change(&self.settings, value);
        self.start(change)
    }

    /// The save's answer: the stored settings, or the refusal. When the
    /// last running save is answered, the last settings event heard while
    /// the saves ran is shown in place of the answer, as it is never older
    /// (`pages::settings_sync`).
    pub fn saved(&mut self, save: Save, answer: Result<AppearanceSettings, CommandError>) {
        self.saving = self.saving.saturating_sub(1);
        let stored = match answer {
            Ok(stored) => Some(stored),
            Err(error) => {
                self.settings = self.settings.with(&save.undo);
                self.error = Some(error_text(&error));
                None
            }
        };
        // A later save still running shows what it asked for; its own
        // answer comes next.
        if self.saving == 0
            && let Some(settings) = self.sync.answered(stored)
        {
            self.settings = settings;
        }
        self.settle_drafts();
    }

    /// The engine announced the stored settings (another window's save, or
    /// a save of this page). A save of this page that is running keeps
    /// showing what it asked for; the event is kept for its answer.
    pub fn follow(&mut self, settings: AppearanceSettings) {
        if let Some(settings) = self.sync.event(settings, self.saving > 0) {
            self.settings = settings;
            self.settle_drafts();
        }
    }

    /// The number a read of the settings is asked with (see `loaded`).
    pub fn heard(&self) -> u64 {
        self.sync.heard()
    }

    /// A read of the stored settings (the page opened, Refresh, the reload
    /// after a window size save), asked for when [`Self::heard`] was
    /// `asked`. An event heard since is newer than the read and stays; so
    /// does a save that is running.
    pub fn loaded(&mut self, settings: AppearanceSettings, asked: u64) {
        if let Some(settings) = self.sync.read(settings, asked, self.saving > 0) {
            self.settings = settings;
            self.settle_drafts();
        }
    }

    /// A color's palette opened or closed: a code half typed in it goes,
    /// so the page shows the stored color and the palette opens on it.
    pub fn drop_draft(&mut self, field: Field) {
        self.drafts[field.index()] = None;
    }

    /// A field's half-typed text stays while it is what the field was left
    /// at; a stored color that differs from it replaces it.
    fn settle_drafts(&mut self) {
        for field in Field::ALL {
            let slot = &mut self.drafts[field.index()];
            if let Some(text) = slot {
                let stored = field.stored(&self.settings);
                if color_of(text).is_some_and(|c| c != stored) {
                    *slot = None;
                }
            }
        }
    }

    /// The window was resized: the size to save now, when a preset was
    /// waiting for this resize.
    pub fn resized(&mut self, size: (u32, u32)) -> Option<(u32, u32)> {
        self.size = size;
        self.resize_arrived()
    }

    /// A preset's resize is taken to have arrived (it did, or the window was
    /// already at the size and none will): the size to save, if a preset
    /// was waiting.
    pub fn resize_arrived(&mut self) -> Option<(u32, u32)> {
        std::mem::take(&mut self.awaiting_resize).then_some(self.size)
    }

    pub fn active_preset(&self) -> Option<WindowPreset> {
        active_preset(self.size)
    }

    /// Keep the current size is off while the window is at a preset or the
    /// card is saving.
    pub fn keep_enabled(&self) -> bool {
        self.window_job.is_none() && self.active_preset().is_none()
    }

    /// A preset was clicked: the size to give the window, then save.
    pub fn preset(&mut self, id: &str) -> Option<WindowPreset> {
        if self.window_job.is_some() {
            return None;
        }
        let preset = WINDOW_PRESETS.into_iter().find(|p| p.id == id)?;
        self.window_error = None;
        self.window_job = Some(WindowJob::Preset(preset.id));
        self.awaiting_resize = true;
        Some(preset)
    }

    /// Keep the current size was clicked.
    pub fn keep(&mut self) -> bool {
        if !self.keep_enabled() {
            return false;
        }
        self.window_error = None;
        self.window_job = Some(WindowJob::Current);
        true
    }

    /// The window size save's answer.
    pub fn window_saved(&mut self, answer: Result<(), CommandError>) {
        self.window_job = None;
        if let Err(error) = answer {
            self.window_error = Some(error_text(&error));
        }
    }
}
