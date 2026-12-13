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

    pub fn get(self, custom: &CustomTheme) -> &str {
        match self {
            CustomColor::Background => &custom.background,
            CustomColor::Surface => &custom.surface,
            CustomColor::Accent => &custom.accent,
            CustomColor::Text => &custom.text,
            CustomColor::TextMuted => &custom.text_muted,
        }
    }

    /// The color's camelCase name inside `customTheme`.
    pub fn key(self) -> &'static str {
        match self {
            CustomColor::Background => "background",
            CustomColor::Surface => "surface",
            CustomColor::Accent => "accent",
            CustomColor::Text => "text",
            CustomColor::TextMuted => "textMuted",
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
            Change::Custom(color, value) => color.set(&mut next.custom, value.clone()),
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
    /// `{ customTheme }`: one of the five colors new. The patch sends all
    /// five (`customTheme` is stored whole), the other four as stored when
    /// the save is made, under the engine's write lock, so a color saved
    /// here never puts back the colors another window saved a moment before.
    Custom(CustomColor, String),
    /// `{ pillColorNormal }` and the other two.
    Pill(PillColor, String),
}

impl Change {
    /// The patch `patch_settings` is sent, over the settings `stored` now.
    pub fn patch(&self, stored: &AppSettings) -> serde_json::Map<String, serde_json::Value> {
        let mut patch = serde_json::Map::new();
        match self {
            Change::Theme(theme) => {
                patch.insert("theme".into(), theme.clone().into());
            }
            Change::Custom(color, value) => {
                let mut custom = stored.custom_theme.clone();
                color.set(&mut custom, value.clone());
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
            Change::Custom(color, value) => format!("customTheme.{}={value}", color.key()),
            Change::Pill(color, value) => format!("{}={value}", color.key()),
        }
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`AppearanceController`).
///
/// Every save, this page's and every other window's, is announced as
/// `SettingsChanged` before the save returns, in the order the saves are
/// stored; the page relies on it (`pages::settings_sync`).
pub trait AppearanceEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<AppearanceSettings, CommandError>;
    /// `patch_settings` with the change: the stored settings after it.
    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError>;
    /// `save_window_size`: `size`, the window's size in logical pixels as
    /// the window reported it after its last resize, as Scribe's opening
    /// size. After a preset that is the size the window really got (Windows
    /// can make it smaller than asked, on a small screen), not the preset's
    /// numbers. Today's command reads the size from the host instead; the
    /// page is handed the window's own resize events and saves once the
    /// resize has arrived.
    fn save_window_size(&self, size: (u32, u32)) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreAppearance(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl AppearanceEngine for CoreAppearance {
    fn settings(&self) -> Result<AppearanceSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(AppearanceSettings::from_settings(&settings))
    }

    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError> {
        // The patch is made from the stored settings under the write lock.
        let stored =
            settings_store::patch_settings_now_with(&self.0, |stored| Ok(change.patch(stored)))?;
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
