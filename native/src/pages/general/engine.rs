//! What the General page asks of the engine: the stored settings and
//! today's `patch_settings` (`app/src-tauri/src/commands/data.rs`), the one
//! command the "App" card's switches send through `actions.updateSettings`
//! (`app/src/App.tsx`). [`CoreGeneral`] is the real engine, the body of
//! that command; a proof run gets the fixture engine
//! (`fixtures::FixtureGeneral`) and the tests their own. The "Updates" card
//! is the update screens' (`update_view`), which the window runs.

use scribe_core::{core::Core, error::CommandError, settings::AppSettings};

/// The six switches of the "App" card (`AppBehaviorSettings` in
/// `app/src/views/Settings.tsx`), in today's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Switch {
    LaunchAtStartup,
    MinimizeToTray,
    OpenHides,
    Notifications,
    Sounds,
    Developer,
}

impl Switch {
    pub const ALL: [Switch; 6] = [
        Switch::LaunchAtStartup,
        Switch::MinimizeToTray,
        Switch::OpenHides,
        Switch::Notifications,
        Switch::Sounds,
        Switch::Developer,
    ];

    /// The setting's camelCase name, as the frontend patches it.
    pub fn key(self) -> &'static str {
        match self {
            Switch::LaunchAtStartup => "launchAtStartup",
            Switch::MinimizeToTray => "minimizeToTray",
            Switch::OpenHides => "dashboardHotkeyToggles",
            Switch::Notifications => "notificationsEnabled",
            Switch::Sounds => "soundsEnabled",
            Switch::Developer => "developerSettingsEnabled",
        }
    }

    /// The row's name, which is also the switch's accessible name.
    pub fn label(self) -> &'static str {
        match self {
            Switch::LaunchAtStartup => "Launch at startup",
            Switch::MinimizeToTray => "Minimize to tray",
            Switch::OpenHides => "Open Scribe hotkey hides it",
            Switch::Notifications => "Notifications",
            Switch::Sounds => "Sounds",
            Switch::Developer => "Developer settings",
        }
    }
}

/// The settings the page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeneralSettings {
    pub launch_at_startup: bool,
    pub minimize_to_tray: bool,
    pub open_hides: bool,
    pub notifications: bool,
    pub sounds: bool,
    pub developer: bool,
}

impl GeneralSettings {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            launch_at_startup: settings.launch_at_startup,
            minimize_to_tray: settings.minimize_to_tray,
            open_hides: settings.dashboard_hotkey_toggles,
            notifications: settings.notifications_enabled,
            sounds: settings.sounds_enabled,
            developer: settings.developer_settings_enabled,
        }
    }

    pub fn get(&self, switch: Switch) -> bool {
        match switch {
            Switch::LaunchAtStartup => self.launch_at_startup,
            Switch::MinimizeToTray => self.minimize_to_tray,
            Switch::OpenHides => self.open_hides,
            Switch::Notifications => self.notifications,
            Switch::Sounds => self.sounds,
            Switch::Developer => self.developer,
        }
    }

    pub fn set(&mut self, switch: Switch, on: bool) {
        let field = match switch {
            Switch::LaunchAtStartup => &mut self.launch_at_startup,
            Switch::MinimizeToTray => &mut self.minimize_to_tray,
            Switch::OpenHides => &mut self.open_hides,
            Switch::Notifications => &mut self.notifications,
            Switch::Sounds => &mut self.sounds,
            Switch::Developer => &mut self.developer,
        };
        *field = on;
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`GeneralController`).
pub trait GeneralEngine: Send + Sync + 'static {
    /// `get_settings`.
    fn settings(&self) -> Result<GeneralSettings, CommandError>;
    /// `patch_settings` with the one field: the stored settings after it.
    fn set(&self, switch: Switch, on: bool) -> Result<GeneralSettings, CommandError>;
}

/// The real engine's answers.
pub struct CoreGeneral(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl GeneralEngine for CoreGeneral {
    fn settings(&self) -> Result<GeneralSettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(GeneralSettings::from_settings(&settings))
    }

    fn set(&self, switch: Switch, on: bool) -> Result<GeneralSettings, CommandError> {
        // The tray's "Launch at startup" calls the same function, so the two
        // write the setting and the sign-in entry one way.
        if switch == Switch::LaunchAtStartup {
            let stored = scribe_core::settings_store::set_launch_at_startup(&self.0, on)?;
            return Ok(GeneralSettings::from_settings(&stored));
        }
        let mut patch = serde_json::Map::new();
        patch.insert(switch.key().to_string(), on.into());
        let stored = scribe_core::settings_store::patch_settings_now(&self.0, &patch)?;
        Ok(GeneralSettings::from_settings(&stored))
    }
}
