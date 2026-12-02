//! What Scribe needs from the desktop outside its windows, for every shell.
//!
//! The engine (`scribe-core`) decides what to do; this crate does it on the
//! operating system; the shell (the Tauri app today, the Slint app in Phase 3)
//! wires the two together. Each module replaces one piece the Tauri plugins
//! provided, writing the same names and formats the plugin did, so a copy of
//! Scribe on this code and a copy on the plugin still understand each other
//! (`docs/NATIVE-PHASE2.md`).
//!
//! The crate depends on `scribe-core`, never the other way round, and on no
//! Tauri or Slint crate.

pub mod logging;

// Filled by the later Phase 2 steps (docs/NATIVE-PHASE2.md, "The steps").
// Declared here, empty, so those lanes never edit the same lines of this file.
pub mod autostart;
pub mod hotkeys;
pub mod instance;
pub mod notify;
pub mod open;

// Step 7 (the native updater): the start guard behind safe mode, and the
// end of the Windows session, which must not count as a failed start.
pub mod session;
pub mod start;
