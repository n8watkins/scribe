//! The stable build's fallback for the native updater
//! (`scribe_core::updates`, `docs/NATIVE-PHASE2.md` step 7, item 3): when the
//! native path fails before it starts a setup, the engine asks
//! `tauri-plugin-updater` to check and install instead, from Rust. The plugin
//! stays registered for this until Phase 5; nothing in the webview uses it.
//!
//! The plugin's install on Windows runs its `on_before_exit` hook, starts the
//! setup and ends the process. The hook here is Tauri's exit clean-up (which
//! stops the engine and releases the single-copy guard), as the plugin's own
//! default. If the setup then does not start, the engine is already stopped,
//! so Scribe starts again in place rather than running on without it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use scribe_core::updates::{self, FallbackError, FallbackSteps, PluginFallback};
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

/// The plugin has no stall limit of its own; this bounds each of its
/// requests (the feed, and the whole download).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub struct TauriPluginFallback {
    app: AppHandle,
}

impl TauriPluginFallback {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    /// The plugin's updater, with the exit clean-up as its hook and a flag
    /// that says the hook ran (the engine is stopped from then on).
    fn updater(
        &self,
        cleaned_up: Arc<AtomicBool>,
    ) -> Result<tauri_plugin_updater::Updater, String> {
        let app = self.app.clone();
        self.app
            .updater_builder()
            .timeout(REQUEST_TIMEOUT)
            .on_before_exit(move || {
                cleaned_up.store(true, Ordering::SeqCst);
                // Started only now: the setup is about to run.
                scribe_desktop::start::START.handed_to_installer();
                app.cleanup_before_exit();
                log::logger().flush();
            })
            .build()
            .map_err(|error| error.to_string())
    }
}

impl PluginFallback for TauriPluginFallback {
    fn check(&self) -> Result<Option<(String, Option<String>)>, String> {
        let updater = self.updater(Arc::new(AtomicBool::new(false)))?;
        tauri::async_runtime::block_on(updater.check())
            .map(|found| found.map(|update| (update.version.clone(), update.body.clone())))
            .map_err(|error| error.to_string())
    }

    fn install(&self, steps: &dyn FallbackSteps) -> Result<(), FallbackError> {
        let failed = |error: String| FallbackError::Failed(error);
        let cleaned_up = Arc::new(AtomicBool::new(false));
        let updater = self.updater(cleaned_up.clone()).map_err(failed)?;
        let found = tauri::async_runtime::block_on(updater.check())
            .map_err(|error| failed(error.to_string()))?;
        let Some(update) = found else {
            return Ok(());
        };
        steps.found(&update.version, update.body.as_deref());
        let mut downloaded: u64 = 0;
        let bytes = tauri::async_runtime::block_on(update.download(
            |chunk, total| {
                downloaded += chunk as u64;
                steps.progress(updates::percent(downloaded, total));
            },
            || {},
        ))
        .map_err(|error| failed(error.to_string()))?;
        // The plugin checked the key and the signed version; the engine
        // checks them again and the signed file name too (a Scribe Dev
        // setup is never installed over Scribe).
        if let Err(reason) = steps.verify(&bytes, &update.signature, &update.version) {
            steps.not_started();
            return Err(FallbackError::Refused(reason));
        }
        // Waits for any dictation to end, then records the plugin as the
        // path that installs this version.
        steps.ready_to_install(&update.version);
        let installed = update.install(&bytes);
        // On Windows the plugin ends the process once the setup starts, so
        // only a failure comes back here.
        let error = installed
            .err()
            .map(|error| error.to_string())
            .unwrap_or_else(|| "the plugin returned without starting the setup".into());
        if !cleaned_up.load(Ordering::SeqCst) {
            // Failed before it stopped Scribe (the bytes did not unpack, say):
            // nothing ran, so a later launch may try again.
            steps.not_started();
        } else {
            // The engine and the single-copy guard are gone: start again.
            log::error!(
                "Update install (plugin): the setup did not start after Scribe stopped ({error}); starting Scribe again"
            );
            log::logger().flush();
            self.app.restart();
        }
        Err(FallbackError::Failed(error))
    }
}
