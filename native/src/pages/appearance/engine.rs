//! What the Appearance page asks of the engine: the stored settings,
//! today's `patch_settings` (`app/src-tauri/src/commands/data.rs`), which
//! the theme cards and the color fields send through
//! `actions.updateSettings` (`app/src/App.tsx`), and today's
//! `save_window_size` (`app/src-tauri/src/commands/shell.rs`), which the
//! "Window size" card sends. [`CoreAppearance`] is the real engine, the
//! bodies of those commands; a proof run gets the fixture engine
//! (`fixtures::FixtureAppearance`) and the tests their own.
//!
//! The window's own look (its palette, the custom colors) is not the page's
//! business: a save makes the engine send `SettingsChanged`, which the
//! window follows (`window.rs`), as every other window does.

use scribe_core::{
    core::Core,
    error::CommandError,
    settings::{AppSettings, CustomTheme},
    settings_store,
};

/// One of the custom theme's five colors (`CustomColorField` in
/// `app/src/views/Themes.tsx`), in today's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CustomColor {
    Background,
    Surface,
    Accent,
    Text,
    TextMuted,
}

impl CustomColor {
    pub const ALL: [CustomColor; 5] = [
        CustomColor::Background,
        CustomColor::Surface,
        CustomColor::Accent,
        CustomColor::Text,
        CustomColor::TextMuted,
    ];

    /// The field's name on the page.
    pub fn label(self) -> &'static str {
        match self {
            CustomColor::Background => "Background",
            CustomColor::Surface => "Surface",
            CustomColor::Accent => "Accent",
            CustomColor::Text => "Text",
            CustomColor::TextMuted => "Muted text",
        }
    }

    pub fn get(self, custom: &CustomTheme) -> &str {
        match self {
            CustomColor::Background => &custom.background,
            CustomColor::Surface => &custom.surface,
            CustomColor::Accent => &custom.accent,
            CustomColor::Text => &custom.text,
            CustomColor::TextMuted => &custom.text_muted,
        }
    }

    pub fn set(self, custom: &mut CustomTheme, value: String) {
        let field = match self {
            CustomColor::Background => &mut custom.background,
            CustomColor::Surface => &mut custom.surface,
            CustomColor::Accent => &mut custom.accent,
            CustomColor::Text => &mut custom.text,
            CustomColor::TextMuted => &mut custom.text_muted,
        };
        *field = value;
    }
}

/// One of the pill's three colors (`PillColorSettings` in
/// `app/src/views/Settings.tsx`), in today's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PillColor {
    Normal,
    Note,
    Background,
}

impl PillColor {
    pub const ALL: [PillColor; 3] = [PillColor::Normal, PillColor::Note, PillColor::Background];

    /// The setting's camelCase name, as the frontend patches it.
    pub fn key(self) -> &'static str {
        match self {
            PillColor::Normal => "pillColorNormal",
            PillColor::Note => "pillColorNote",
            PillColor::Background => "pillColorBackground",
        }
    }

    /// The row's name.
    pub fn label(self) -> &'static str {
        match self {
            PillColor::Normal => "Pill color",
            PillColor::Note => "Note pill color",
            PillColor::Background => "Pill background",
        }
    }

    /// The color input's accessible name (`aria-label`).
    pub fn field_label(self) -> &'static str {
        match self {
            PillColor::Normal => "Pill color",
            PillColor::Note => "Note pill color",
            PillColor::Background => "Pill background color",
        }
    }

    /// The words under the row's name.
    pub fn description(self) -> &'static str {
        match self {
            PillColor::Normal => "Waveform and dot color while you dictate.",
            PillColor::Note => "Waveform and dot color while you take a note.",
            PillColor::Background => "Background color of the pill.",
        }
    }
}

/// The settings the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppearanceSettings {
    /// The stored theme key, as stored (an unknown one shows Midnight).
    pub theme: String,
    pub custom: CustomTheme,
    pub pill_normal: String,
    pub pill_note: String,
    pub pill_background: String,
}

impl AppearanceSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            theme: settings.theme.clone(),
            custom: settings.custom_theme.clone(),
            pill_normal: settings.pill_color_normal.clone(),
            pill_note: settings.pill_color_note.clone(),
            pill_background: settings.pill_color_background.clone(),
        }
    }

    pub fn pill(&self, color: PillColor) -> &str {
        match color {
            PillColor::Normal => &self.pill_normal,
            PillColor::Note => &self.pill_note,
            PillColor::Background => &self.pill_background,
        }
    }

    pub fn set_pill(&mut self, color: PillColor, value: String) {
        let field = match color {
            PillColor::Normal => &mut self.pill_normal,
            PillColor::Note => &mut self.pill_note,
            PillColor::Background => &mut self.pill_background,
        };
        *field = value;
    }

    /// `change` applied, as the page shows it at once.
    pub fn with(&self, change: &Change) -> Self {
        let mut next = self.clone();
        match change {
            Change::Theme(theme) => next.theme = theme.clone(),
            Change::Custom(custom) => next.custom = custom.clone(),
            Change::Pill(color, value) => next.set_pill(*color, value.clone()),
        }
        next
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// What one save changes: today's `updateSettings` patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// `{ theme }`.
    Theme(String),
    /// `{ customTheme }`: all five colors, one of them new.
    Custom(CustomTheme),
    /// `{ pillColorNormal }` and the other two.
    Pill(PillColor, String),
}

impl Change {
    /// The patch `patch_settings` is sent.
    pub fn patch(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut patch = serde_json::Map::new();
        match self {
            Change::Theme(theme) => {
                patch.insert("theme".into(), theme.clone().into());
            }
            Change::Custom(custom) => {
                patch.insert(
                    "customTheme".into(),
                    serde_json::to_value(custom).unwrap_or_default(),
                );
            }
            Change::Pill(color, value) => {
                patch.insert(color.key().into(), value.clone().into());
            }
        }
        patch
    }

    /// What the change is, for the log and the fixture's journal.
    pub fn describe(&self) -> String {
        match self {
            Change::Theme(theme) => format!("theme={theme}"),
            Change::Custom(custom) => format!(
                "customTheme={} {} {} {} {}",
                custom.background, custom.surface, custom.accent, custom.text, custom.text_muted
            ),
            Change::Pill(color, value) => format!("{}={value}", color.key()),
        }
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`AppearanceController`).
pub trait AppearanceEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<AppearanceSettings, CommandError>;
    /// `patch_settings` with the change: the stored settings after it.
    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError>;
    /// `save_window_size`: the window's size as Scribe's opening size, in
    /// logical pixels: the preset the window was just given, or (Keep the
    /// current size) the size the window has, which the page follows
    /// (today's command asks the host for it; the native host's answer is
    /// the same number, from the same resize).
    fn save_window_size(&self, size: (u32, u32)) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreAppearance(pub Core);

impl AppearanceEngine for CoreAppearance {
    fn settings(&self) -> Result<AppearanceSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(AppearanceSettings::from_settings(&settings))
    }

    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError> {
        let stored = settings_store::patch_settings_now(&self.0, &change.patch())?;
        Ok(AppearanceSettings::from_settings(&stored))
    }

    /// The body of today's `save_window_size`.
    fn save_window_size(&self, (width, height): (u32, u32)) -> Result<(), CommandError> {
        let core = &self.0;
        let state = core.backend();
        let _writes = settings_store::lock(state.settings_writes());
        let mut settings = state.db()?.get_settings()?;
        settings.window_width = Some(width as i32);
        settings.window_height = Some(height as i32);
        settings.window_size_logical = true;
        state.db()?.save_settings(&settings)?;
        settings_store::emit_changed(core.host().as_ref(), &settings);
        log::info!("Saved default window size {}x{}", width, height);
        Ok(())
    }
}
