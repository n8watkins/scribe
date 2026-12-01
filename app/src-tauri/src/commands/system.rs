//! Commands for what a window asks of the desktop: a notification and a link.
//! They replace `@tauri-apps/plugin-notification` and
//! `@tauri-apps/plugin-opener` (docs/NATIVE-PHASE2.md, step 5).

use crate::{error::CommandError, Core};

/// Shows a system notification, the way the engine's own do (`Host::notify`),
/// for news the window has while the user is in another app. The window
/// checks the notifications setting before it asks.
#[tauri::command]
pub fn notify(
    core: tauri::State<'_, Core>,
    title: String,
    body: String,
) -> Result<(), CommandError> {
    core.host()
        .notify(&title, &body)
        .map_err(|error| CommandError::new("notify_failed", error))
}

/// Opens a link in the user's browser. Only `https` links: the page that asks
/// cannot start a program or open a file this way.
/// `async` so Tauri runs it off the main thread, as the plugin's own
/// `open_url` command did: handing a link to the system can take a moment.
#[tauri::command(async)]
pub fn open_link(url: String) -> Result<(), CommandError> {
    scribe_desktop::open::check_link(&url)
        .map_err(|message| CommandError::new("invalid_url", message))?;
    scribe_desktop::open::link(&url).map_err(|error| CommandError::new("open_url_failed", error))
}
