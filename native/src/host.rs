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
#[cfg(windows)]
use scribe_desktop::autostart::Entry;
use scribe_desktop::{
    autostart::SignInEntry,
    hotkeys::{HotKey, HotkeyService},
    notify::Sender,
};

use crate::args::Args;
use crate::state::ShellState;
use crate::this_copy::ThisCopy;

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

/// Why a copy that is not the installed Scribe refuses to write the sign-in
/// entry, said the same way everywhere.
pub const SIGN_IN_REFUSED: &str = "This copy of the native shell is not the installed Scribe, so it does not change the startup entry.";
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
    /// The sign-in entry: refused unless [`NativeHost::with_sign_in`] gave
    /// one ([`sign_in_for_this_copy`] in the shell).
    sign_in: SignInEntry,
    /// Which copy this host serves: a test copy's unless
    /// [`NativeHost::for_copy`] said otherwise. Decides who notifications
    /// are from.
    copy: ThisCopy,
    /// The engine, for what reaches the shell from outside it (a hotkey, a
    /// second launch). Filled by `engine::start`.
    cell: CoreCell,
    exit_code: AtomicI32,
    exit_asked: AtomicBool,
    /// Set once the shell's exit path runs ([`NativeHost::quitting`]); never
    /// cleared.
    quitting: AtomicBool,
}

/// Why a link was not opened while the shell quits.
const QUITTING: &str = "Scribe is quitting";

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
            sign_in: SignInEntry::refused(SIGN_IN_REFUSED),
            copy: ThisCopy::Test,
            cell,
            exit_code: AtomicI32::new(0),
            exit_asked: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
        })
    }

    /// The shell's exit path has begun (the event loop ended for good):
    /// from now on no link opens ([`Host::open_url`]), so a GitHub sign-in
    /// whose code arrives after Quit never opens the browser.
    pub fn quitting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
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

    /// Who this copy's notifications are from ([`ThisCopy::notification_sender`]):
    /// in the installed copy Scribe itself, the identifier the Tauri app
    /// sends as, which on Windows is the AppUserModelID on the installer's
    /// Start menu shortcut, so the toast has Scribe's name and icon and
    /// Windows' notification settings for Scribe apply. Every other copy
    /// (and every host until [`NativeHost::for_copy`] says otherwise) sends
    /// under a name of its own and as no installed app, so on Windows the
    /// toast carries no AppUserModelID of Scribe's (it shows as
    /// PowerShell's), wherever its exe was copied to.
    pub fn notification_sender(&self) -> Sender {
        self.copy.notification_sender(self.flavor)
    }

    /// The host for `copy`: in the installed copy its notifications are
    /// Scribe's ([`NativeHost::notification_sender`]). Every host starts as
    /// a test copy's.
    pub fn for_copy(mut self, copy: ThisCopy) -> Self {
        self.copy = copy;
        self
    }

    /// The host with `sign_in` as its sign-in entry, in place of the refused
    /// one every host starts with.
    pub fn with_sign_in(mut self, sign_in: SignInEntry) -> Self {
        self.state.set_sign_in_allowed(sign_in.is_allowed());
        self.sign_in = sign_in;
        self
    }

    /// Whether this copy may read and write its sign-in entry (it is the
    /// installed Scribe).
    pub fn sign_in_allowed(&self) -> bool {
        self.sign_in.is_allowed()
    }
}

/// The rule behind [`sign_in_for_copy`], with its two reads of the system
/// passed in so a test runs it on a fake registry: `installed` says whether
/// this exe is the installed copy, `make` builds the real entry. The copy is
/// decided by the one rule every switch-time gate uses
/// ([`ThisCopy::decide`]): a run on a data folder of its own or a proof is a
/// test copy wherever its exe sits, and is refused before anything is read.
pub fn sign_in_for(
    args: &Args,
    installed: impl FnOnce() -> bool,
    make: impl FnOnce() -> Option<SignInEntry>,
) -> SignInEntry {
    sign_in_for_copy(ThisCopy::decide(args, installed), make)
}

/// The sign-in entry `copy` may keep: the installed copy
/// ([`ThisCopy::Installed`]) gets the entry `make` builds; any other copy a
/// refused one, so a test copy never points the installed Scribe's entry at
/// itself.
pub fn sign_in_for_copy(copy: ThisCopy, make: impl FnOnce() -> Option<SignInEntry>) -> SignInEntry {
    if copy.is_installed()
        && let Some(entry) = make()
    {
        return entry;
    }
    SignInEntry::refused(SIGN_IN_REFUSED)
}

/// The sign-in entry this copy may keep: in the installed copy
/// ([`ThisCopy::of_this_exe`]), the real `Run` value named after the
/// product, the one the Tauri app writes, starting this exe with the sign-in
/// flag. Anywhere else (a data folder of its own, a proof, a build folder, a
/// copied exe, a CI runner's artifact, every other system) a refused one.
pub fn sign_in_for_this_copy(flavor: Flavor, copy: ThisCopy) -> SignInEntry {
    sign_in_for_copy(copy, || real_entry(flavor))
}

/// The real `Run` value for this exe (Windows only).
#[cfg(windows)]
fn real_entry(flavor: Flavor) -> Option<SignInEntry> {
    match Entry::for_this_app(
        flavor.product_name(),
        &[scribe_core::autostart::SIGN_IN_FLAG],
    ) {
        Ok(entry) => Some(SignInEntry::new(
            entry,
            scribe_desktop::autostart::UserRunKeys::system(),
        )),
        Err(error) => {
            log::warn!("This copy's path could not be read. {error}");
            None
        }
    }
}

#[cfg(not(windows))]
fn real_entry(_flavor: Flavor) -> Option<SignInEntry> {
    None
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

    /// The installed copy (the one the sign-in entry is allowed for,
    /// `sign_in_for_this_copy`: this exe is the installed Scribe and the run
    /// is not a test copy's) keeps the GitHub sign-in where the Tauri app
    /// has always kept it, the plain identifier, so a user signed in with
    /// today's app is signed in after the switch. Every other copy has an
    /// entry of its own, as the notification sender (`<identifier>.native`):
    /// GitHub's refresh tokens are single-use, so sharing one entry with the
    /// installed Scribe would sign it out (`native/README.md`, "Switching
    /// over").
    fn credential_service(&self) -> String {
        if self.sign_in.is_allowed() {
            self.flavor.identifier().to_string()
        } else {
            format!("{}.native", self.flavor.identifier())
        }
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

    fn show_file(&self, path: &Path) -> Result<(), String> {
        scribe_desktop::open::show_file(path)
    }

    /// Refused once the shell is quitting ([`NativeHost::quitting`]): a
    /// GitHub sign-in whose code arrives after Quit must not open the
    /// browser for an app that is gone.
    fn open_url(&self, url: &str) -> Result<(), String> {
        if self.quitting.load(Ordering::SeqCst) {
            log::info!("Did not open a link: the shell is quitting");
            return Err(QUITTING.into());
        }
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

    /// The pill shows whether text or voice is sent.
    fn sends_voice(&self) -> bool {
        true
    }

    /// And whether a note is recorded, so Q and A may switch what records.
    fn letters_choose(&self) -> bool {
        true
    }

    /// It has the pages of it, once they exist (`scribe_core::ambient`).
    fn listens_all_day(&self) -> bool {
        true
    }

    /// It has the card, the red mark with Stop and the switch for it
    /// (`docs/CALLS.md`). Nothing asks or records before the user turns the
    /// switch on.
    fn records_calls(&self) -> bool {
        true
    }

    /// Real in the installed copy: whether the entry starts this exe and
    /// Windows' Startup apps switch is on. Any other copy answers "no".
    fn launch_at_login(&self) -> Result<bool, String> {
        self.sign_in.is_enabled().map_err(|error| error.to_string())
    }

    /// Real in the installed copy: writes this exe's entry, or removes it
    /// when it starts this exe (another program's is left alone). Any other
    /// copy refuses with [`SIGN_IN_REFUSED`].
    fn set_launch_at_login(&self, enabled: bool) -> Result<(), String> {
        let result = if enabled {
            self.sign_in.enable()
        } else {
            self.sign_in.disable()
        };
        result.map_err(|error| error.to_string())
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
    fn no_link_opens_once_the_shell_is_quitting() {
        let host = host();
        host.quitting();
        // Refused before the opener is reached: nothing opens in a test.
        assert_eq!(
            host.open_url("https://github.com/login/device"),
            Err(QUITTING.to_string())
        );
    }

    /// The installed copy's host sends as Scribe, exactly as the Tauri app
    /// (`Sender::for_this_app(identifier)` for an installed exe): the
    /// identifier, which is the Start menu shortcut's AppUserModelID.
    #[test]
    fn the_installed_copys_notifications_are_scribes() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let host = NativeHost::new(
                Folders::under("/tmp/scribe-native-host-test").paths(),
                flavor,
                Arc::new(ShellState::new()),
                Box::new(NoWindow),
                false,
            )
            .unwrap()
            .for_copy(ThisCopy::Installed);
            let sender = host.notification_sender();
            assert_eq!(sender, Sender::new(flavor.identifier(), true));
            assert_eq!(sender.app_user_model_id(), Some(flavor.identifier()));
            // A host told it serves a test copy stays as before.
            let test = host.for_copy(ThisCopy::Test).notification_sender();
            assert_eq!(test.app_user_model_id(), None);
        }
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

    /// The installed copy's host (the sign-in entry is allowed) reads the
    /// entry today's app wrote, the plain identifier; a test copy's (the
    /// entry is refused, as every run before the switch is) never does.
    #[test]
    fn the_installed_copy_keeps_the_plain_credential_entry_and_a_test_copy_never_does() {
        use scribe_desktop::autostart::{Entry, MemoryRunKeys, SignInEntry};

        for flavor in [Flavor::Stable, Flavor::Dev] {
            let make = || {
                NativeHost::new(
                    Folders::under("/tmp/scribe-native-host-test").paths(),
                    flavor,
                    Arc::new(ShellState::new()),
                    Box::new(NoWindow),
                    false,
                )
                .unwrap()
            };
            let installed = make().with_sign_in(SignInEntry::new(
                Entry::new(
                    flavor.product_name(),
                    r"C:\Program Files\Scribe\scribe-native.exe",
                    &[scribe_core::autostart::SIGN_IN_FLAG],
                ),
                MemoryRunKeys::with_startup_list(),
            ));
            assert!(installed.sign_in_allowed());
            assert_eq!(installed.credential_service(), flavor.identifier());

            let test_copy = make().with_sign_in(SignInEntry::refused("a test copy"));
            assert!(!test_copy.sign_in_allowed());
            assert_eq!(
                test_copy.credential_service(),
                format!("{}.native", flavor.identifier())
            );
        }
    }

    /// The decision is the one the other switch-time gates use: a run on a
    /// data folder of its own is a test copy wherever its exe sits, so its
    /// credential entry is never the plain one; only a run that is neither
    /// (the installed copy) gets the plain entry.
    #[test]
    fn the_credential_entry_follows_the_installed_copy_rule() {
        use scribe_desktop::autostart::{Entry, MemoryRunKeys, SignInEntry};

        let entry = || {
            Some(SignInEntry::new(
                Entry::new(
                    Flavor::Stable.product_name(),
                    r"C:\Program Files\Scribe\scribe-native.exe",
                    &[scribe_core::autostart::SIGN_IN_FLAG],
                ),
                MemoryRunKeys::with_startup_list(),
            ))
        };
        let host_with = |sign_in: SignInEntry| host().with_sign_in(sign_in);
        let service_of = |args: &Args, installed: bool| {
            host_with(sign_in_for(args, || installed, entry)).credential_service()
        };

        let own_folder = Args {
            data_dir: Some("a-folder".into()),
            ..Args::default()
        };
        let plain = Flavor::Dev.identifier().to_string();
        let own = format!("{plain}.native");
        assert_eq!(
            service_of(&own_folder, true),
            own,
            "a data folder of its own"
        );
        assert_eq!(
            service_of(&Args::default(), false),
            own,
            "not the installed exe"
        );
        assert_eq!(
            service_of(&Args::default(), true),
            plain,
            "the installed copy"
        );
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

    /// A host is given no sign-in entry unless the shell hands it one, and
    /// a copy that is not the installed Scribe (every test, every build
    /// folder, every system but an installed Windows copy) gets a refused one.
    #[test]
    fn a_copy_that_is_not_installed_never_writes_the_sign_in_entry() {
        let built = sign_in_for_this_copy(
            Flavor::Stable,
            ThisCopy::of_this_exe(Flavor::Stable, &Args::default()),
        );
        assert!(!built.is_allowed());
        for host in [host(), host().with_sign_in(built)] {
            assert!(!host.sign_in_allowed());
            assert_eq!(host.launch_at_login(), Ok(false));
            assert_eq!(
                host.set_launch_at_login(true),
                Err(SIGN_IN_REFUSED.to_string())
            );
            assert_eq!(
                host.set_launch_at_login(false),
                Err(SIGN_IN_REFUSED.to_string())
            );
            assert_eq!(host.launch_at_login(), Ok(false));
        }
    }

    fn args(line: &str) -> Args {
        crate::args::parse(line.split(' ').map(std::ffi::OsString::from))
    }

    /// An exe in the install folder that runs on a data folder of its own
    /// (`--data-dir`, which `main` also fills from `SCRIBE_NATIVE_DATA_DIR`)
    /// or as a proof (`--proof-screen`, `--frame-proof`) is a test copy,
    /// not the installed Scribe: it never gets the real entry, so it can
    /// neither write the owner's `Run\Scribe` value nor read it. Every run
    /// before the switch is one of these. Only a plain run of the installed
    /// exe (as at sign-in, `--minimized`) keeps the entry. On a fake
    /// registry, never the real one.
    #[test]
    fn a_data_folder_or_proof_run_never_gets_the_entry_even_in_the_install_folder() {
        use scribe_desktop::autostart::{Entry, MemoryRunKeys, SignInEntry};

        let exe = r"C:\Users\A User\AppData\Local\Scribe\Scribe.exe";
        let tauri = format!("\"{exe}\" --minimized");
        let made = |keys: &MemoryRunKeys| {
            let keys = keys.clone();
            move || {
                Some(SignInEntry::new(
                    Entry::new("Scribe", exe, &[scribe_core::autostart::SIGN_IN_FLAG]),
                    keys,
                ))
            }
        };

        for line in [
            r"scribe-native --data-dir C:\scratch",
            r"scribe-native --data-dir=C:\scratch --minimized",
            r"scribe-native --data-dir C:\scratch --proof-screen",
            "scribe-native --proof-screen",
            "scribe-native --frame-proof",
        ] {
            let keys = MemoryRunKeys::with_startup_list();
            keys.put_command("Scribe", &tauri);
            let mut asked = false;
            let host = host().with_sign_in(sign_in_for(
                &args(line),
                || {
                    asked = true;
                    true
                },
                made(&keys),
            ));
            assert!(!host.sign_in_allowed(), "{line}");
            assert!(!asked, "{line}: the install folders were read");
            assert_eq!(
                host.set_launch_at_login(true),
                Err(SIGN_IN_REFUSED.to_string()),
                "{line}"
            );
            assert_eq!(
                host.set_launch_at_login(false),
                Err(SIGN_IN_REFUSED.to_string()),
                "{line}"
            );
            assert_eq!(host.launch_at_login(), Ok(false), "{line}");
            assert_eq!(keys.commands()["Scribe"], tauri, "{line}");
        }

        // The installed exe started plainly, or at sign-in, keeps the entry;
        // one that is not installed does not.
        for (line, installed, allowed) in [
            ("scribe-native", true, true),
            ("scribe-native --minimized", true, true),
            ("scribe-native --minimized", false, false),
        ] {
            let keys = MemoryRunKeys::with_startup_list();
            let host = host().with_sign_in(sign_in_for(&args(line), || installed, made(&keys)));
            assert_eq!(host.sign_in_allowed(), allowed, "{line}");
        }
    }

    /// The installed copy's host reads and writes the entry the Tauri app
    /// wrote (here a fake registry, never the real one): turning it on over
    /// the Tauri app's entry leaves one value, pointing at this exe, quoted
    /// for the spaces in its path; turning it off removes it.
    #[test]
    fn the_installed_copys_host_keeps_the_tauri_apps_entry() {
        use scribe_desktop::autostart::{Entry, MemoryRunKeys, SignInEntry};

        let keys = MemoryRunKeys::with_startup_list();
        let tauri = r"C:\Users\A User\AppData\Local\Scribe\Scribe.exe --minimized";
        keys.put_command("Scribe", tauri);
        let exe = r"C:\Program Files\Scribe\scribe-native.exe";
        let host = host().with_sign_in(
            SignInEntry::new(
                Entry::new(
                    Flavor::Stable.product_name(),
                    exe,
                    &[scribe_core::autostart::SIGN_IN_FLAG],
                ),
                keys.clone(),
            )
            // The Tauri exe is still there (an invented path).
            .with_program_check(|path| path.ends_with(r"\Scribe\Scribe.exe")),
        );
        assert!(host.sign_in_allowed());
        // Another existing program's entry is not this copy's, and "off"
        // leaves it.
        assert_eq!(host.launch_at_login(), Ok(false));
        assert_eq!(host.set_launch_at_login(false), Ok(()));
        assert_eq!(
            keys.commands().get("Scribe").map(String::as_str),
            Some(tauri)
        );

        assert_eq!(host.set_launch_at_login(true), Ok(()));
        assert_eq!(keys.commands().len(), 1);
        assert_eq!(
            keys.commands()["Scribe"],
            r#""C:\Program Files\Scribe\scribe-native.exe" --minimized"#
        );
        assert_eq!(host.launch_at_login(), Ok(true));

        assert_eq!(host.set_launch_at_login(false), Ok(()));
        assert!(keys.commands().is_empty());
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
