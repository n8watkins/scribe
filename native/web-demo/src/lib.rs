//! Scribe's real native window in the browser, on sample data, with a
//! scripted dictation (`docs/WEB-DEMO.md`).
//!
//! What it shows is the native shell's own: `ui/shell.slint` with every
//! `.slint` file under it (compiled by `build.rs`, not copied), and the
//! Rust that fills those pages and answers their controls, compiled here
//! from `native/src` by path: each page's controller, model, `show.rs` and
//! fixture engine, the sidebar's pages (`nav`), the settings search, the
//! error wording and the pill's state (`pill`, `wave`). The engine's types
//! come from the engine's own source (`engine/`).
//!
//! What this crate adds is what runs that window in a page instead of on
//! Windows: the frame around the pages (`frame`, in place of the shell's
//! `window.rs`, which is bound to the real engine and Win32), the sample
//! engines and the scripted dictation (`sample`), and the pill on a canvas
//! of its own (`pill_canvas`, in place of `pill_window.rs`).
//!
//! The page gets a few functions and nothing else (the Slint license
//! allows no Slint API to be exposed): `set_scene`, `reset`, `dictate` and
//! `set_theme`.
#![cfg(target_arch = "wasm32")]
// The shell's modules are compiled here as they are: what only the Windows
// shell calls has no caller in the demo, and the real engine adapters'
// imports go unused where those adapters are left out.
#![allow(dead_code, unused_imports, unused_variables, clippy::all)]

/// Slint's generated code for `native/ui/shell.slint`, as `crate::ui` in
/// the shell.
#[allow(unsafe_code)]
pub mod ui {
    slint::include_modules!();
}

// The shell's own modules, by path.
#[path = "../../src/clock.rs"]
pub mod clock;
#[path = "../../src/demo_text.rs"]
pub mod demo_text;
#[path = "../../src/friendly_error.rs"]
pub mod friendly_error;
#[path = "../../src/jobs.rs"]
pub mod jobs;
#[path = "../../src/nav.rs"]
pub mod nav;
#[path = "../../src/pill.rs"]
pub mod pill;
#[path = "../../src/settings_search.rs"]
pub mod settings_search;
#[path = "../../src/wave.rs"]
pub mod wave;

/// The pages the demo runs, each the shell's own module
/// (`native/src/pages/<page>.rs` and its folder). The pages left out need
/// what a browser cannot give or the demo must not do (a microphone, files,
/// the network, a sign-in, the user's data); `frame::SHOWN` lists the ones
/// in, and `docs/WEB-DEMO.md` says why each other one is out.
#[path = "../../src/pages"]
pub mod pages {
    pub mod appearance;
    pub mod dictation_page;
    pub mod general;
    pub mod history;
    pub mod home;
    pub mod hotkeys;
    pub mod models;
    pub mod settings_sync;
    pub mod stats;
    pub mod words;
}

/// What the shell's pages call on the window (`window.rs` in the shell).
pub mod window {
    use crate::ui::ScribeWindow;

    /// Appearance's window size presets size the window on Windows; the
    /// demo's window is the page's canvas, which keeps its size.
    pub fn set_seen_size(_ui: &ScribeWindow, width: f32, height: f32) {
        log::info!("On a PC the window would now be {width} by {height}");
    }
}

mod data;
mod frame;
mod pill_canvas;
mod sample;

use wasm_bindgen::prelude::*;

/// Starts the demo: the main window in `<canvas id="canvas">` and the pill
/// in `<canvas id="pill-canvas">`, on Home. Loading the module runs it; a
/// second call does nothing.
#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    thread_local! {
        static STARTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if STARTED.with(|started| started.replace(true)) {
        return Ok(());
    }
    console_error_panic_hook::set_once();
    let _ = console_log::init_with_level(log::Level::Warn);
    sample::run().map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Shows a scene: the window in one state, as the build page tells its
/// story (`scenes.json`, and the release's `demo.json`): `home`,
/// `dictate`, `live`, `history`, `notes`, `models`, `words`, `themes`. An
/// unknown id shows Home.
#[wasm_bindgen]
pub fn set_scene(id: &str) {
    sample::with(|demo| demo.set_scene(id));
}

/// Everything as the page first showed it.
#[wasm_bindgen]
pub fn reset() {
    sample::with(sample::Demo::reset);
}

/// Plays the scripted dictation, as the title bar's Start button does.
#[wasm_bindgen]
pub fn dictate() {
    sample::with(sample::Demo::dictate);
}

/// One of Scribe's color themes by its setting's name: `midnight`,
/// `ocean`, `slate`, `emerald`, `violet`, `daylight`.
#[wasm_bindgen]
pub fn set_theme(name: &str) {
    sample::with(|demo| demo.set_theme(name));
}
