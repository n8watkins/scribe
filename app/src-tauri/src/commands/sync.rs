//! Commands of the `sync` domain (note_sync, github_backup, github_oauth,
//! sync_history, note_analysis).

use super::off_main_core;
use scribe_core::core::Core;

use crate::{
    error::CommandError,
    github_oauth::{GithubDeviceStart, GithubStatus},
    settings::AppSettings,
    transcript::Transcript,
};

/// Runs the user's notes-analysis prompt over a saved transcript via the
/// configured local LLM server and stores the result on the row. Async so
/// the (possibly slow) local inference happens on a blocking worker. The
/// Notes view only offers this for notes, but any transcript id works.
#[tauri::command]
pub async fn analyze_note(
    core: tauri::State<'_, Core>,
    transcript_id: String,
) -> Result<Transcript, CommandError> {
    let core = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = core.backend();
        // Read everything up front and drop the DB lock before the
        // long-running HTTP call.
        let (settings, transcript) = {
            let db = state.db()?;
            let settings = db.get_settings()?;
            let transcript = db.get_transcript_by_id(&transcript_id)?.ok_or_else(|| {
                CommandError::new(
                    "transcript_not_found",
                    format!(
                        "Transcript {} was not found in local history.",
                        transcript_id
                    ),
                )
            })?;
            (settings, transcript)
        };

        if !settings.notes_analysis_enabled {
            return Err(CommandError::new(
                "note_analysis_disabled",
                "Notes analysis is turned off in Settings.",
            ));
        }

        let outcome = crate::note_analysis::analyze_text(
            &settings.notes_analysis_endpoint,
            &settings.notes_analysis_model,
            &settings.notes_analysis_prompt,
            &transcript.text,
        )?;

        let saved =
            state
                .db()?
                .save_note_analysis(&transcript_id, &outcome.analysis, &outcome.model);
        saved
    })
    .await
    .map_err(|error| CommandError::new("note_analysis_failed", error.to_string()))?
}

/// Health check for the local LLM (notes analysis) server. Uses the supplied
/// `endpoint` when given — so the Settings card can test a typed-but-unsaved
/// value — otherwise the saved `notes_analysis_endpoint`. Returns
/// `reachable: false` for a down server rather than erroring; only an
/// inaccessible settings store produces an `Err`.
#[tauri::command]
pub async fn llm_status(
    core: tauri::State<'_, Core>,
    endpoint: Option<String>,
) -> Result<crate::note_analysis::LlmStatus, CommandError> {
    off_main_core(core.inner().clone(), move |core| {
        let state = core.backend();
        let endpoint = match endpoint {
            Some(endpoint) => endpoint,
            None => state.db()?.get_settings()?.notes_analysis_endpoint,
        };
        Ok(crate::note_analysis::check_status(&endpoint))
    })
    .await
}

/// The GitHub backup page's commands below are thin: the work is in
/// `scribe_core::github_oauth` and `note_sync`, which the native page calls
/// too. Each runs on a blocking worker.
///
/// The three sign-in commands run on the worker as they always did: a panic
/// in one comes back as `github_auth_failed`, not `command_failed`.
async fn auth_blocking<T, F>(core: Core, work: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce(&Core) -> Result<T, CommandError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || work(&core))
        .await
        .map_err(|error| CommandError::new("github_auth_failed", error.to_string()))?
}

#[tauri::command]
pub async fn github_status(core: tauri::State<'_, Core>) -> Result<GithubStatus, CommandError> {
    off_main_core(core.inner().clone(), crate::github_oauth::status).await
}

/// Step 1 of the GitHub device flow: requests a device + user code, opens the
/// verification URL in the browser, and returns the code for the UI to show.
/// Does NOT block on polling: the frontend then calls `github_device_poll`.
#[tauri::command]
pub async fn github_device_start(
    core: tauri::State<'_, Core>,
) -> Result<GithubDeviceStart, CommandError> {
    auth_blocking(core.inner().clone(), crate::github_oauth::start_device_flow).await
}

/// Step 2 of the GitHub device flow: polls until the user authorizes (or the
/// code expires / is denied), stores the token in the keyring, records the
/// connected login in settings, and returns the updated settings. Long-running.
#[tauri::command]
pub async fn github_device_poll(
    core: tauri::State<'_, Core>,
    device_code: String,
    interval: u64,
) -> Result<AppSettings, CommandError> {
    auth_blocking(core.inner().clone(), move |core| {
        crate::github_oauth::finish_device_flow(core, &device_code, interval)
    })
    .await
}

/// Cancels an active GitHub device flow and prevents its token from being
/// persisted if authorization completes after the user cancels.
#[tauri::command]
pub fn github_device_cancel(
    core: tauri::State<'_, Core>,
    device_code: String,
) -> Result<(), CommandError> {
    crate::github_oauth::cancel_device_flow(core.inner(), &device_code);
    Ok(())
}

/// Clears the stored GitHub token and fully resets the GitHub backup settings:
/// both backup toggles off, the connected login and target repo cleared. A later
/// reconnect then starts clean rather than silently resuming pushes to a stale
/// repo. Returns the updated settings.
#[tauri::command]
pub async fn github_disconnect(core: tauri::State<'_, Core>) -> Result<AppSettings, CommandError> {
    auth_blocking(core.inner().clone(), crate::github_oauth::disconnect).await
}

/// Pushes the current notes (is_note=1 only) to the configured GitHub repo as
/// dated Markdown, and, when "Back up all transcripts" is on, the full-history
/// transcript dump (`note_sync::sync_now`). The daily files are regenerated
/// from the DB, so this is safe to run repeatedly.
#[tauri::command]
pub async fn github_sync_now(
    core: tauri::State<'_, Core>,
) -> Result<crate::github_backup::SyncReport, CommandError> {
    let core = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::note_sync::sync_now(&core))
        .await
        .map_err(|error| CommandError::new("github_sync_failed", error.to_string()))?
}

#[tauri::command]
pub async fn github_sync_activity(
    core: tauri::State<'_, Core>,
) -> Result<Option<crate::sync_history::GitHubSyncActivity>, CommandError> {
    off_main_core(core.inner().clone(), move |core| {
        core.backend().db()?.get_github_sync_activity()
    })
    .await
}
