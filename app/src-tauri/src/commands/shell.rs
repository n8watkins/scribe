//! Commands that belong to the shell itself (windows, the release page, the
//! updater), not to an engine domain. No P1-3 lane owns this file.

use super::off_main_core;
use crate::{error::CommandError, settings::AppSettings, settings_store, Core};

#[tauri::command]
pub fn open_dashboard(core: tauri::State<'_, Core>) -> Result<(), CommandError> {
    core.host().open_dashboard(None)
}

/// Shows or hides the floating pill (the calling window) without ever
/// activating it, so the app the user dictates into keeps the foreground
/// (`crate::pill_window`). On the main thread, where the window lives.
#[tauri::command]
pub fn set_pill_visible(window: tauri::WebviewWindow, visible: bool) -> Result<(), CommandError> {
    if window.label() != "pill" {
        return Err(CommandError::new(
            "not_the_pill",
            "Only the floating pill shows and hides itself this way.",
        ));
    }
    crate::pill_window::set_visible(&window, visible)
        .map_err(|error| CommandError::new("pill_window_failed", error))
}

/// Saves the main window's current inner size, in logical pixels, as the size
/// Scribe opens at (Appearance > Window size). Restored at launch by
/// `window_size::restore`.
#[tauri::command]
pub async fn save_window_size(core: tauri::State<'_, Core>) -> Result<AppSettings, CommandError> {
    off_main_core(core.inner().clone(), move |core| {
        let state = core.backend();
        let (width, height) = core.host().main_window_logical_size().ok_or_else(|| {
            CommandError::new("window_size_unavailable", "Could not read the window size.")
        })?;

        let _writes = settings_store::lock(state.settings_writes());
        let mut settings = state.db()?.get_settings()?;
        settings.window_width = Some(width as i32);
        settings.window_height = Some(height as i32);
        settings.window_size_logical = true;
        state.db()?.save_settings(&settings)?;
        settings_store::emit_changed(core.host().as_ref(), &settings);
        log::info!("Saved default window size {}x{}", width, height);
        Ok(settings)
    })
    .await
}

/// What the updater shows (the overlay, the chip, the Updates panel); the
/// same payload as the `scribe:update-state` event. The main window asks
/// for it as soon as its page runs, which is also how the start guard
/// learns the window answered (`scribe_desktop::start`).
/// Off the main thread: the start guard writes its counter file then.
#[tauri::command]
pub async fn update_state(
    window: tauri::Window,
    core: tauri::State<'_, Core>,
) -> Result<crate::updates::UpdateSnapshot, CommandError> {
    let main_window = window.label() == "main";
    off_main_core(core.inner().clone(), move |core| {
        if main_window {
            scribe_desktop::start::START.window_answered();
        }
        Ok(core.updates().snapshot(core.host().as_ref()))
    })
    .await
}

/// Checks this flavor's feed: `background` is the window's focus check,
/// which honors "Automatically check for updates" and announces a new
/// version; otherwise it is the panel's "Check for updates". Refused on
/// macOS and Linux, where Scribe is paused (`crate::platform_pause`).
#[tauri::command]
pub async fn update_check(
    core: tauri::State<'_, Core>,
    background: Option<bool>,
) -> Result<crate::updates::UpdateCheckResult, CommandError> {
    use crate::platform_pause;
    if !platform_pause::checks_for_updates(platform_pause::Os::current()) {
        return Err(CommandError::new(
            platform_pause::CHECKS_PAUSED,
            platform_pause::CHECKS_PAUSED_MESSAGE,
        ));
    }
    let background = background.unwrap_or(false);
    off_main_core(core.inner().clone(), move |core| {
        crate::updates::check_now(core, background)
    })
    .await
}

/// Installs the newest update (the panel's Install button): returns at
/// once; progress arrives as `scribe:update-state`.
#[tauri::command]
pub fn update_install(core: tauri::State<'_, Core>) -> Result<(), CommandError> {
    crate::updates::start_install(core.inner())
}

#[tauri::command]
pub fn open_release_page(url: Option<String>) -> Result<(), CommandError> {
    let url = url.unwrap_or_else(|| crate::updates::RELEASES_PAGE_URL.to_string());
    // A page of Scribe's repository only, as the browser will resolve it
    // (the native shell's release page runs the same rule).
    let url = scribe_desktop::open::release_link(&url)
        .map_err(|_| CommandError::new("invalid_url", "Refusing to open a non-release URL."))?;
    scribe_desktop::open::link(&url).map_err(|error| CommandError::new("open_url_failed", error))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crafted link in release notes cannot open another GitHub page: the
    /// command refuses it before anything is opened (only refusals are
    /// tried here, so no test opens a browser).
    #[test]
    fn the_release_page_command_refuses_a_link_out_of_the_repository() {
        for url in [
            "https://github.com/n8watkins/scribe/../../other/repo",
            "https://github.com/n8watkins/scribe/%2e%2e/%2e%2e/other/repo",
            "https://user@github.com/n8watkins/scribe/releases",
            "https://github.com:8443/n8watkins/scribe/releases",
            "https://github.com/n8watkins/scribe",
            "https://evil.example/n8watkins/scribe/",
        ] {
            let error = open_release_page(Some(url.to_string())).expect_err(url);
            assert_eq!(error.code, "invalid_url", "{url}");
        }
    }
}
