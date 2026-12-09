//! Commands of the `hotkeys` domain (hotkeys, remote_command,
//! platform/linux).
//!
//! The hotkeys are registered and checked through the `Core`'s host.

use scribe_core::core::Core;

use super::off_main_core;
use crate::{
    error::CommandError,
    hotkeys::{self, HotkeyStatus},
    settings::AppSettings,
    settings_store,
};

/// Shows the desktop's GlobalShortcuts dialog again after it was cancelled
/// (Wayland), then reports the hotkeys.
#[tauri::command]
pub async fn bind_portal_shortcuts(
    core: tauri::State<'_, Core>,
) -> Result<HotkeyStatus, CommandError> {
    off_main_core(core.inner().clone(), |core| {
        #[cfg(target_os = "linux")]
        {
            crate::platform::shortcuts::bind_again()
                .map_err(|message| CommandError::new("portal_shortcuts_failed", message))?;
            let settings = core.backend().db()?.get_settings()?;
            hotkeys::status(core, &settings.hotkeys)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = core;
            Err(CommandError::new(
                "portal_shortcuts_unsupported",
                "Desktop-managed shortcuts exist only on Linux.",
            ))
        }
    })
    .await
}

/// Opens the desktop's own settings for Scribe's shortcuts (Wayland, on
/// portals that offer it).
#[tauri::command]
pub async fn configure_portal_shortcuts(core: tauri::State<'_, Core>) -> Result<(), CommandError> {
    off_main_core(core.inner().clone(), |_| {
        #[cfg(target_os = "linux")]
        {
            crate::platform::shortcuts::configure()
                .map_err(|message| CommandError::new("portal_shortcuts_failed", message))
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(CommandError::new(
                "portal_shortcuts_unsupported",
                "Desktop-managed shortcuts exist only on Linux.",
            ))
        }
    })
    .await
}

#[tauri::command]
pub async fn get_hotkey_status(core: tauri::State<'_, Core>) -> Result<HotkeyStatus, CommandError> {
    off_main_core(core.inner().clone(), |core| {
        let settings = core.backend().db()?.get_settings()?;
        hotkeys::status(core, &settings.hotkeys)
    })
    .await
}

#[tauri::command]
pub async fn rebind_hotkey(
    core: tauri::State<'_, Core>,
    action: String,
    shortcut: String,
) -> Result<HotkeyStatus, CommandError> {
    off_main_core(core.inner().clone(), move |core| {
        let action = hotkeys::HotkeyAction::parse(&action)?;
        hotkeys::rebind(core, action, shortcut)
    })
    .await
}

/// Sets whether a single-shot bind (Toggle, Paste, Open Dashboard) acts on key
/// press or release. Rejected for Hold-to-Talk, which is push-to-talk. Re-runs
/// registration so the toggle watcher picks up the new edge, then persists.
#[tauri::command]
pub async fn set_hotkey_trigger(
    core: tauri::State<'_, Core>,
    action: String,
    trigger: crate::settings::TriggerEdge,
) -> Result<HotkeyStatus, CommandError> {
    off_main_core(core.inner().clone(), move |core| {
        let action = hotkeys::HotkeyAction::parse(&action)?;
        hotkeys::set_trigger(core, action, trigger)
    })
    .await
}

#[tauri::command]
pub async fn reset_hotkeys_to_defaults(
    core: tauri::State<'_, Core>,
) -> Result<HotkeyStatus, CommandError> {
    off_main_core(core.inner().clone(), hotkeys::reset_to_defaults).await
}

/// Loads the production (stable-flavor) hotkey defaults. Exposed for the Dev
/// flavor's Developer panel so you can switch Dev back to your real binds when
/// running it alone. Sets `dev_hotkeys_seeded` so the one-shot dev seeding
/// never re-applies the Dev binds on the next launch.
#[tauri::command]
pub async fn load_production_hotkey_defaults(
    core: tauri::State<'_, Core>,
) -> Result<HotkeyStatus, CommandError> {
    off_main_core(core.inner().clone(), move |core| {
        let state = core.backend();
        let _writes = settings_store::lock(state.settings_writes());
        let mut settings = state.db()?.get_settings()?;
        let previous_hotkeys = settings.hotkeys.clone();
        let next_hotkeys = AppSettings::default().hotkeys;

        hotkeys::validate_hotkeys(&next_hotkeys)?;
        let failures = hotkeys::replace_hotkeys(core, &previous_hotkeys, &next_hotkeys)?;

        settings.hotkeys = next_hotkeys.clone();
        settings.dev_hotkeys_seeded = true;
        if let Err(error) = state.db()?.save_settings(&settings) {
            let _ = hotkeys::replace_hotkeys(core, &next_hotkeys, &previous_hotkeys);
            return Err(error);
        }

        settings_store::emit_changed(core.host().as_ref(), &settings);
        hotkeys::emit_registration_failures(core.host().as_ref(), &failures);
        hotkeys::status(core, &settings.hotkeys)
    })
    .await
}
