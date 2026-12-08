//! The shell's one window in Stage 1a: live engine state, drawn by Slint's
//! software renderer. The real screens replace it in later stages; what
//! stays is how it is shown (never taking the focus unless the user asked)
//! and how the host reaches it from other threads ([`SlintPort`]).
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex, PoisonError};

use scribe_core::{error::CommandError, host::no_main_window};
use slint::ComponentHandle;

use crate::host::WindowPort;
use crate::state::{ShellState, View};
use crate::ui::StatusWindow;

type Size = Arc<Mutex<Option<(u32, u32)>>>;

/// The winit backend with the software renderer, the only one this build
/// links (Traybay's D41). Windows are created without the focus; the pill's
/// also off screen, frameless and see-through (`pill_window`).
pub fn select_backend() -> Result<(), slint::PlatformError> {
    WINIT.store(true, std::sync::atomic::Ordering::SeqCst);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| {
            if crate::pill_window::creating() {
                crate::pill_window::window_attributes(attributes)
            } else {
                attributes.with_active(false)
            }
        })
        .select()
}

/// Set once the shell chose the winit backend: its windows are native
/// windows, which the Windows calls (`win`) reach. Never set in tests on
/// Slint's headless platform.
static WINIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the shell's windows are winit's (see [`select_backend`]).
pub fn on_winit() -> bool {
    WINIT.load(std::sync::atomic::Ordering::SeqCst)
}

/// What the window says about the copy it belongs to.
pub struct About<'a> {
    pub app_name: &'a str,
    pub version: &'a str,
    pub data_folder: &'a str,
}

/// The window, on the UI thread.
pub struct MainWindow {
    ui: StatusWindow,
    size: Size,
}

impl MainWindow {
    pub fn new(about: &About<'_>) -> Result<Self, slint::PlatformError> {
        let ui = StatusWindow::new()?;
        ui.set_app_name(about.app_name.into());
        ui.set_version(about.version.into());
        ui.set_data_folder(about.data_folder.into());
        apply_view(&ui, &View::default());
        let size: Size = Arc::default();
        let cache = size.clone();
        ui.on_resized(move |width, height| {
            *cache.lock().unwrap_or_else(PoisonError::into_inner) = logical(width, height);
        });
        Ok(Self { ui, size })
    }

    /// The window as the host reaches it from any thread.
    pub fn port(&self) -> SlintPort {
        SlintPort {
            window: self.ui.as_weak(),
            size: self.size.clone(),
        }
    }

    /// Shows `state` now and after each of its changes. The change arrives
    /// on an engine thread; the window is written on the UI thread.
    pub fn follow(&self, state: &Arc<ShellState>) {
        apply_view(&self.ui, &state.view());
        let window = self.ui.as_weak();
        let shown = state.clone();
        state.on_change(move || {
            // The state is read on the UI thread, when the window is
            // written: a view read here and posted could be drawn after a
            // newer one. Fails only once the event loop is gone.
            let shown = shown.clone();
            let _ = window.upgrade_in_event_loop(move |ui| apply_view(&ui, &shown.view()));
        });
    }

    /// Runs `closed` when the user closes the window. The window stays as it
    /// is: the caller ends the shell, which takes the window with it.
    pub fn on_close(&self, closed: impl Fn() + 'static) {
        self.ui.window().on_close_requested(move || {
            closed();
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// The first show, without taking the focus (the backend creates every
    /// window inactive). Later shows and hides go through [`SlintPort`].
    pub fn show_without_focus(&self) -> Result<(), slint::PlatformError> {
        self.ui.show()?;
        let size = self
            .ui
            .window()
            .size()
            .to_logical(self.ui.window().scale_factor());
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) =
            logical(size.width, size.height);
        Ok(())
    }
}

fn logical(width: f32, height: f32) -> Option<(u32, u32)> {
    (width >= 1.0 && height >= 1.0).then(|| (width.round() as u32, height.round() as u32))
}

/// Writes the engine state into the window.
pub fn apply_view(ui: &StatusWindow, view: &View) {
    ui.set_status(view.status.as_str().into());
    ui.set_error(view.error.as_str().into());
    ui.set_model(view.model.as_str().into());
    ui.set_engine(view.engine.as_str().into());
    ui.set_live_text(view.live_text.as_str().into());
    ui.set_last_transcript(view.last_transcript.as_str().into());
}

/// The window for the host: every call is carried out on the UI thread.
pub struct SlintPort {
    window: slint::Weak<StatusWindow>,
    size: Size,
}

impl WindowPort for SlintPort {
    /// The user asked for the window, so it comes to the front. Stage 1a has
    /// one screen, so the route is not used yet.
    fn open(&self, _route: Option<&str>) -> Result<(), CommandError> {
        self.window
            .upgrade_in_event_loop(|ui| reveal(&ui))
            .map_err(|_| no_main_window())
    }

    fn toggle(&self) -> Result<(), CommandError> {
        self.window
            .upgrade_in_event_loop(|ui| {
                if in_front(&ui) {
                    conceal(&ui);
                } else {
                    reveal(&ui);
                }
            })
            .map_err(|_| no_main_window())
    }

    fn logical_size(&self) -> Option<(u32, u32)> {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn quit(&self) {
        // Fails only when no event loop ever ran; then there is none to end.
        let _ = slint::quit_event_loop();
    }
}

/// Shows the window in front. On Windows through Win32 only: Slint must not
/// learn that the window was hidden, or its next show would be its own.
fn reveal(ui: &StatusWindow) {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        crate::win::show_active(window);
        return;
    }
    if let Err(error) = ui.show() {
        log::warn!("The window could not be shown: {error}");
    }
}

fn conceal(ui: &StatusWindow) {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        crate::win::hide(window);
        return;
    }
    if let Err(error) = ui.hide() {
        log::warn!("The window could not be hidden: {error}");
    }
}

/// Whether the window is on screen and the one the user is working in.
fn in_front(ui: &StatusWindow) -> bool {
    #[cfg(windows)]
    if let Some(window) = crate::win::hwnd_of(ui.window()) {
        return crate::win::is_visible(window) && crate::win::is_foreground(window);
    }
    ui.window().is_visible()
}
