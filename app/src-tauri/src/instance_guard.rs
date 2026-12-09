//! What the shell does around the single-copy guard
//! (`scribe_desktop::instance`): it hands the guard to Tauri, so Tauri's exit
//! clean-up releases it. Launches that arrive before the app is ready wait in
//! `scribe_desktop::instance::LaunchGate`, which the native shell shares.

use scribe_desktop::instance::Guard;
use tauri::{Manager, Resource, ResourceId, Runtime};

/// The guard as a resource of the app, freed by `cleanup_before_exit`.
struct HeldGuard(#[allow(dead_code)] Guard);

impl Resource for HeldGuard {}

/// Makes Tauri's `cleanup_before_exit` release the single-copy guard.
///
/// Tauri ends the process with `process::exit`, which runs no destructors, so
/// a guard kept in a local of `run()` is never dropped. That matters when
/// Scribe restarts itself (after an in-app update): the new copy is started
/// after the clean-up and must find the lock free, or it would hand its launch
/// to the copy that is exiting and exit too, leaving nothing running. Nothing
/// else may close the returned resource: that would release the lock while
/// Scribe runs.
pub fn hold_until_cleanup<R: Runtime>(app: &impl Manager<R>, guard: Guard) -> ResourceId {
    app.resources_table().add(HeldGuard(guard))
}
