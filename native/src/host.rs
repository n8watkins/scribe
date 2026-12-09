//! [`NativeHost`]: the engine's [`Host`] with no Tauri and no web view.
//!
//! `native/README.md` lists each of the 20 calls as real, partial or stub.
//! Events and the tray's two lines go to the [`ShellState`] the window
//! shows; files, links, notifications and global hotkeys go through
//! `scribe-desktop`, the same code the Tauri shell runs; the window calls go
//! to a [`WindowPort`], which the Slint window answers on the UI thread.
#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use scribe_core::{
    app_state::AppStatus,
    core::CoreCell,
    error::CommandError,
    events::CoreEvent,
    host::{Flavor, Host, no_main_window},
    paths::Paths,
    settings::AppSettings,
};
use scribe_desktop::{
    hotkeys::{HotKey, HotkeyService},
    notify::Sender,
};

use crate::state::ShellState;

/// The app's version as this shell was built with it (build.rs): a Dev
/// build's own, or the engine crate's.
pub const APP_VERSION: &str = env!("SCRIBE_NATIVE_VERSION");

/// Stable or Dev, as this shell was built (build.rs; Dev unless the build
/// says otherwise).
pub fn built_flavor() -> Flavor {
    match env!("SCRIBE_NATIVE_FLAVOR") {
        "stable" => Flavor::Stable,
        _ => Flavor::Dev,
    }
}

/// The shell's main window as the host reaches it, from any thread.
pub trait WindowPort: Send + Sync + 'static {
    /// Shows the window in front, on a route (`None` is the default one).
    fn open(&self, route: Option<&str>) -> Result<(), CommandError>;
    /// Shows the window in front on the page it shows: a second launch.
    fn bring_forward(&self) -> Result<(), CommandError> {
        self.open(None)
    }
    /// Hides the window when it is in front, else shows it in front.
    fn toggle(&self) -> Result<(), CommandError>;
    /// The window's inner size in logical pixels.
    fn logical_size(&self) -> Option<(u32, u32)>;
    /// Asks the event loop to end. Only asks: it returns at once.
    fn quit(&self);
}

/// No window at all: the window calls answer as the engine expects of a
/// shell without one, and a quit only shows in [`NativeHost::exit_code`].
/// For tests and for the time before the window exists.
#[derive(Debug, Default)]
pub struct NoWindow;

impl WindowPort for NoWindow {
    fn open(&self, _route: Option<&str>) -> Result<(), CommandError> {
        Err(no_main_window())
    }

    fn toggle(&self) -> Result<(), CommandError> {
        Err(no_main_window())
    }

    fn logical_size(&self) -> Option<(u32, u32)> {
        None
    }

    fn quit(&self) {}
}

/// Why a stubbed call refuses, said the same way everywhere.
const SIGN_IN_STUB: &str =
    "The native shell does not read or write the sign-in entry before it replaces Scribe.";
const HOTKEYS_OFF: &str =
    "Global hotkeys are off in this copy of the native shell (start it with --hotkeys).";

/// The engine's host in the native shell.
pub struct NativeHost {
    paths: Paths,
    flavor: Flavor,
    version: String,
    state: Arc<ShellState>,
    window: Box<dyn WindowPort>,
    /// None unless the shell was started with `--hotkeys`.
    hotkeys: Option<HotkeyService>,
    /// The engine, for what reaches the shell from outside it (a hotkey, a
    /// second launch). Filled by `engine::start`.
    cell: CoreCell,
    exit_code: AtomicI32,
    exit_asked: AtomicBool,
}

impl NativeHost {
    /// The host over `paths`, showing the engine in `state` and reaching the
    /// main window through `window`. With `hotkeys` it starts the global
    /// hotkey service (one per process), which holds no key until the engine
    /// registers one.
    pub fn new(
        paths: Paths,
        flavor: Flavor,
        state: Arc<ShellState>,
        window: Box<dyn WindowPort>,
        hotkeys: bool,
    ) -> Result<Self, String> {
        let cell = CoreCell::new();
        let hotkeys = if hotkeys {
            let pressed = cell.clone();
            let service = HotkeyService::start(
                move |shortcut, event| match pressed.get() {
                    Some(core) => scribe_core::hotkeys::handle_shortcut(&core, &shortcut, event),
                    None => log::warn!("Scribe is still starting; ignored a hotkey"),
                },
                // macOS only, where the native shell does not run.
                |task| slint::invoke_from_event_loop(task).map_err(|error| error.to_string()),
            )
            .map_err(|error| error.to_string())?;
            Some(service)
        } else {
            None
        };
        Ok(Self {
            paths,
            flavor,
            version: APP_VERSION.to_string(),
            state,
            window,
            hotkeys,
            cell,
            exit_code: AtomicI32::new(0),
            exit_asked: AtomicBool::new(false),
        })
    }

    /// The cell the engine is found through once it runs.
    pub fn cell(&self) -> &CoreCell {
        &self.cell
    }

    /// What the window shows.
    pub fn state(&self) -> &Arc<ShellState> {
        &self.state
    }

    /// A second launch: the window comes to the front on the page it shows
    /// (the Tauri shell's `process_second_launch` shows it and navigates
    /// nowhere).
    pub fn bring_forward(&self) -> Result<(), CommandError> {
        self.window.bring_forward()
    }

    /// Whether this copy holds global hotkeys (`--hotkeys`).
    pub fn hotkeys_enabled(&self) -> bool {
        self.hotkeys.is_some()
    }

    /// The code of the last [`Host::exit`], or `None` when nothing asked the
    /// shell to exit.
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_asked
            .load(Ordering::SeqCst)
            .then(|| self.exit_code.load(Ordering::SeqCst))
    }

    /// Forgets an exit the shell refused (an update waiting for a dictation).
    pub fn clear_exit(&self) {
        self.exit_asked.store(false, Ordering::SeqCst);
    }

    /// Who this copy's notifications are from. Until the switch, never the
    /// installed Scribe: the sender has a name of its own and is not an
    /// installed copy, so on Windows the toast carries no AppUserModelID of
    /// Scribe's (it shows as PowerShell's, as a build run from its target
    /// folder does), wherever this exe was copied to.
    pub fn notification_sender(&self) -> Sender {
        Sender::new(&format!("{}.native", self.flavor.identifier()), false)
    }

    /// Stub: whether the system starts this app at sign-in. Always "no"
    /// before the switch: the entry named after this flavor belongs to the
    /// installed Scribe, and reporting it as this copy's would be wrong.
    fn launch_at_login_stub(&self) -> Result<bool, String> {
        Ok(false)
    }

    /// Stub: writing or removing the sign-in entry. Refused before the
    /// switch: it would point the installed Scribe's entry at this copy.
    fn set_launch_at_login_stub(&self, _enabled: bool) -> Result<(), String> {
        Err(SIGN_IN_STUB.to_string())
    }
}

impl Host for NativeHost {
    /// Real: every event reaches the shell's state, and the window follows.
    fn emit(&self, event: CoreEvent) {
        self.state.apply(&event);
    }

    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn flavor(&self) -> Flavor {
        self.flavor
    }

    /// Until the switch, an entry of this shell's own, as the notification
    /// sender: the installed Scribe's GitHub sign-in is never read,
    /// refreshed or deleted by this copy (GitHub's refresh tokens are
    /// single-use, so sharing one entry would sign the installed app out).
    /// At the switch it becomes the plain identifier (`native/README.md`,
    /// "Switching over").
    fn credential_service(&self) -> String {
        format!("{}.native", self.flavor.identifier())
    }

    /// Real: the tray tooltip's status word (`tray`), also shown in the
    /// window.
    fn update_tray_status(&self, status: AppStatus) {
        self.state.set_status(&status);
    }

    /// Real: the tray tooltip's speech-model line, also shown in the window.
    fn update_engine_summary(&self, summary: String) {
        self.state.set_engine_summary(summary);
    }

    /// Real: the tray menu's "Launch at startup" check mark follows the
    /// stored setting.
    fn sync_settings(&self, settings: &AppSettings) {
        self.state.set_launch_at_startup(settings.launch_at_startup);
    }

    /// Real: the main window in front, on the route's page (Home when none
    /// is named). The pages themselves are placeholders until Stage 4.
    fn open_dashboard(&self, route: Option<&str>) -> Result<(), CommandError> {
        self.window.open(route)
    }

    fn toggle_dashboard(&self) -> Result<(), CommandError> {
        self.window.toggle()
    }

    fn main_window_logical_size(&self) -> Option<(u32, u32)> {
        self.window.logical_size()
    }

    fn app_version(&self) -> String {
        self.version.clone()
    }

    /// Only asks the event loop to end, so it is safe from any thread; the
    /// shell's exit path then stops the engine (`main.rs`).
    fn exit(&self, code: i32) {
        self.exit_code.store(code, Ordering::SeqCst);
        self.exit_asked.store(true, Ordering::SeqCst);
        self.window.quit();
    }

    fn open_path(&self, path: &Path) -> Result<(), String> {
        scribe_desktop::open::path(path)
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        scribe_desktop::open::link(url)
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        scribe_desktop::notify::show(&self.notification_sender(), title, body)
    }

    fn register_shortcut(&self, shortcut: HotKey) -> Result<(), String> {
        match &self.hotkeys {
            Some(service) => service
                .register(shortcut)
                .map_err(|error| error.to_string()),
            None => Err(HOTKEYS_OFF.to_string()),
        }
    }

    fn unregister_shortcut(&self, shortcut: HotKey) -> Result<(), String> {
        match &self.hotkeys {
            Some(service) => service
                .unregister(shortcut)
                .map_err(|error| error.to_string()),
            None => Err(HOTKEYS_OFF.to_string()),
        }
    }

    fn is_shortcut_registered(&self, shortcut: HotKey) -> bool {
        self.hotkeys
            .as_ref()
            .is_some_and(|service| service.is_registered(shortcut))
    }

    /// Without `--hotkeys` the engine starts no key watcher either.
    fn hotkeys_enabled(&self) -> bool {
        self.hotkeys.is_some()
    }

    fn launch_at_login(&self) -> Result<bool, String> {
        self.launch_at_login_stub()
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), String> {
        self.set_launch_at_login_stub(enabled)
    }
}

#[cfg(test)]
mod tests {
    use scribe_desktop::hotkeys::HotKey;

    use super::*;
    use crate::data_folder::Folders;

    fn host() -> NativeHost {
        NativeHost::new(
            Folders::under("/tmp/scribe-native-host-test").paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap()
    }

    #[test]
    fn the_version_is_the_engines_unless_the_build_gave_one() {
        let host = host();
        assert_eq!(host.app_version(), APP_VERSION);
        assert!(
            APP_VERSION
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit()),
            "{APP_VERSION}"
        );
        // This shell's own package version is a placeholder, never reported.
        assert_ne!(APP_VERSION, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn notifications_never_carry_the_installed_scribes_identity() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let host = NativeHost::new(
                Folders::under("/tmp/scribe-native-host-test").paths(),
                flavor,
                Arc::new(ShellState::new()),
                Box::new(NoWindow),
                false,
            )
            .unwrap();
            let sender = host.notification_sender();
            // No AppUserModelID at all on Windows, wherever the exe is.
            assert_eq!(sender.app_user_model_id(), None);
            assert!(!sender.installed());
            // And where the identifier is the sender (macOS), not Scribe's.
            for installed in [Flavor::Stable, Flavor::Dev] {
                assert_ne!(sender.identifier(), installed.identifier());
            }
        }
    }

    /// The GitHub sign-in is this copy's own: never the entry an installed
    /// Scribe of either flavor keeps its token under.
    #[test]
    fn the_github_credential_is_never_the_installed_scribes() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let host = NativeHost::new(
                Folders::under("/tmp/scribe-native-host-test").paths(),
                flavor,
                Arc::new(ShellState::new()),
                Box::new(NoWindow),
                false,
            )
            .unwrap();
            let service = host.credential_service();
            assert_eq!(service, format!("{}.native", flavor.identifier()));
            for installed in [Flavor::Stable, Flavor::Dev] {
                assert_ne!(service, installed.identifier());
            }
        }
    }

    #[test]
    fn an_exit_is_recorded_and_can_be_refused() {
        let host = host();
        assert_eq!(host.exit_code(), None);
        host.exit(75);
        assert_eq!(host.exit_code(), Some(75));
        host.clear_exit();
        assert_eq!(host.exit_code(), None);
        host.exit(0);
        assert_eq!(host.exit_code(), Some(0));
    }

    #[test]
    fn the_sign_in_entry_is_never_written_before_the_switch() {
        let host = host();
        assert_eq!(host.launch_at_login(), Ok(false));
        assert_eq!(
            host.set_launch_at_login(true),
            Err(SIGN_IN_STUB.to_string())
        );
        assert_eq!(
            host.set_launch_at_login(false),
            Err(SIGN_IN_STUB.to_string())
        );
        assert_eq!(host.launch_at_login(), Ok(false));
    }

    #[test]
    fn without_hotkeys_every_key_is_refused_with_the_reason() {
        use global_hotkey::hotkey::{Code, Modifiers};

        let host = host();
        assert!(!host.hotkeys_enabled());
        let key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F9);
        assert_eq!(host.register_shortcut(key), Err(HOTKEYS_OFF.to_string()));
        assert!(!host.is_shortcut_registered(key));
        assert_eq!(host.unregister_shortcut(key), Err(HOTKEYS_OFF.to_string()));
    }

    #[test]
    fn without_a_window_the_window_calls_answer_as_the_engine_expects() {
        let host = host();
        assert_eq!(
            host.open_dashboard(None).unwrap_err().code,
            "window_not_found"
        );
        assert_eq!(
            host.toggle_dashboard().unwrap_err().code,
            "window_not_found"
        );
        assert_eq!(host.main_window_logical_size(), None);
    }

    #[test]
    fn the_trays_two_lines_reach_the_window() {
        let host = host();
        host.update_tray_status(AppStatus::Transcribing);
        host.update_engine_summary("Whisper Small · loaded".into());
        let view = host.state().view();
        assert_eq!(view.status, "Transcribing");
        assert_eq!(view.engine, "Whisper Small · loaded");
    }

    #[test]
    fn the_launch_at_startup_tick_follows_the_stored_setting() {
        let host = host();
        let mut settings = AppSettings {
            launch_at_startup: true,
            ..AppSettings::default()
        };
        host.sync_settings(&settings);
        assert!(host.state().view().launch_at_startup);
        settings.launch_at_startup = false;
        host.sync_settings(&settings);
        assert!(!host.state().view().launch_at_startup);
    }
}
