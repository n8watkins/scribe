//! Which copy of the native shell this is, decided once at start, before
//! anything is written: the installed Scribe, or a test copy.
//!
//! **The installed copy** is the exe an installer put in place, run plainly:
//! its folder is one an installer recorded for the product
//! (`scribe_core::autostart::is_installed_copy`, Windows only; the rule
//! `autostart::reconcile_at_launch` writes the sign-in entry by), and the run
//! has no data folder of its own and is no proof (no `--data-dir`, no
//! `SCRIBE_NATIVE_DATA_DIR`, no `--proof-screen`, no `--frame-proof`). It is
//! Scribe: it runs in the installed Scribe's own folders (`data_folder`),
//! takes the global hotkeys, updates itself, carries a pre-rebrand folder
//! forward, keeps the sign-in entry and the GitHub sign-in the Tauri app
//! kept, and sends its notifications as Scribe. No flag turns any of that
//! off, and none is needed.
//!
//! **Every other copy** is a test copy: a development build, a copied or
//! portable exe, a CI runner's artifact, and any run with a data folder of
//! its own or a proof, even of the installed exe. It refuses to start
//! without a data folder of its own, as before the switch, and keeps the
//! flags (`--hotkeys`, `--updates`) that turn on what would otherwise act on
//! the installed Scribe or the user's system.
//!
//! A run that names a data folder or a proof is a test copy before anything
//! is read, so such a run never even asks the registry.
#![forbid(unsafe_code)]

use scribe_core::host::Flavor;
use scribe_desktop::notify::Sender;

use crate::args::Args;
use crate::engine::StartOptions;

/// Which copy this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisCopy {
    /// The exe an installer put in place, run plainly: Scribe itself.
    Installed,
    /// Anything else: a data folder of its own, a proof, or an exe no
    /// installer recorded.
    Test,
}

impl ThisCopy {
    /// The rule, with the system read passed in so a test runs it both
    /// ways: `installed_exe` says whether this exe sits in a folder an
    /// installer recorded, and is asked only for a plain run.
    pub fn decide(args: &Args, installed_exe: impl FnOnce() -> bool) -> Self {
        let test_run = args.data_dir.is_some() || args.proof_screen || args.frame_proof;
        if !test_run && installed_exe() {
            ThisCopy::Installed
        } else {
            ThisCopy::Test
        }
    }

    /// The rule for this process: `args` as `main` read them (the
    /// environment's data folder already copied into `args.data_dir`), and
    /// the registry's record of `flavor`'s install folders (Windows only;
    /// every other system has no installed copy).
    pub fn of_this_exe(flavor: Flavor, args: &Args) -> Self {
        Self::decide(args, || {
            cfg!(windows) && scribe_core::autostart::is_installed_copy(flavor)
        })
    }

    pub fn is_installed(self) -> bool {
        self == ThisCopy::Installed
    }

    /// Whether this copy takes the global hotkeys: always in the installed
    /// copy, else only with `--hotkeys`.
    pub fn hotkeys(self, args: &Args) -> bool {
        self.is_installed() || args.hotkeys
    }

    /// Whether the updater acts on this computer (the launch check and its
    /// install, the six-hourly check, safe mode, the Updates card's Install,
    /// an update's setup at exit): always in the installed copy, else only
    /// with `--updates`.
    pub fn updates(self, args: &Args) -> bool {
        self.is_installed() || args.updates
    }

    /// What the engine's start may do: the pre-rebrand migration (whose
    /// clean-up deletes the old folder) always in the installed copy, as the
    /// Tauri app runs it, else only with `--updates`, as before the switch.
    pub fn start_options(self, args: &Args) -> StartOptions {
        StartOptions {
            pre_rebrand_migration: self.is_installed() || args.updates,
        }
    }

    /// Who this copy's notifications are from. The installed copy sends as
    /// Scribe, exactly as the Tauri app does: the flavor's identifier as the
    /// sender, which on Windows is the AppUserModelID the installer puts on
    /// the Start menu shortcut, so the toast has Scribe's name and icon and
    /// Windows' notification settings for Scribe apply. A test copy sends
    /// under a name of its own (`<identifier>.native`) and as no installed
    /// app (on Windows PowerShell's), never as the installed Scribe.
    pub fn notification_sender(self, flavor: Flavor) -> Sender {
        match self {
            ThisCopy::Installed => Sender::new(flavor.identifier(), true),
            ThisCopy::Test => Sender::new(&format!("{}.native", flavor.identifier()), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Args {
        crate::args::parse(line.split_whitespace().map(std::ffi::OsString::from))
    }

    /// Lines the installed exe is started with: plainly from the Start menu,
    /// at sign-in, by an update's setup, with a remote command, and with the
    /// pre-switch flags that are now no-ops for it.
    const PLAIN: [&str; 6] = [
        "Scribe.exe",
        "Scribe.exe --minimized",
        "Scribe.exe toggle",
        "Scribe.exe --hotkeys",
        "Scribe.exe --updates",
        "Scribe.exe --no-dialog --exit-after-ms 5000",
    ];

    /// Lines that are test copies wherever the exe sits.
    const TEST_RUNS: [&str; 6] = [
        r"Scribe.exe --data-dir C:\trial",
        r"Scribe.exe --data-dir=C:\trial --hotkeys --minimized",
        r"Scribe.exe --data-dir C:\trial --updates",
        "Scribe.exe --proof-screen",
        "Scribe.exe --frame-proof",
        r"Scribe.exe --data-dir C:\trial --frame-proof",
    ];

    #[test]
    fn the_installed_exe_run_plainly_is_the_installed_copy() {
        for line in PLAIN {
            assert_eq!(
                ThisCopy::decide(&args(line), || true),
                ThisCopy::Installed,
                "{line}"
            );
        }
    }

    /// A development build, a copied or portable exe, a runner's artifact:
    /// no installer recorded its folder, so it is a test copy, run plainly
    /// or not.
    #[test]
    fn an_exe_no_installer_recorded_is_a_test_copy() {
        for line in PLAIN.iter().chain(TEST_RUNS.iter()) {
            assert_eq!(
                ThisCopy::decide(&args(line), || false),
                ThisCopy::Test,
                "{line}"
            );
        }
    }

    /// A data folder of its own (also from `SCRIBE_NATIVE_DATA_DIR`, which
    /// `main` copies into `args.data_dir`) or a proof makes a test copy even
    /// of the installed exe, and the registry is never read for it.
    #[test]
    fn a_data_folder_or_a_proof_is_a_test_copy_even_in_the_install_folder() {
        for line in TEST_RUNS {
            let mut asked = false;
            let copy = ThisCopy::decide(&args(line), || {
                asked = true;
                true
            });
            assert_eq!(copy, ThisCopy::Test, "{line}");
            assert!(!asked, "{line}: the install folders were read");
        }
        let from_env = Args {
            data_dir: Some("C:\\trial".into()),
            ..Args::default()
        };
        assert_eq!(ThisCopy::decide(&from_env, || true), ThisCopy::Test);
    }

    /// Nothing on this system is an installed Windows copy: a test binary
    /// (in a build folder, on any system) is always a test copy.
    #[test]
    fn this_test_binary_is_a_test_copy() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            assert_eq!(
                ThisCopy::of_this_exe(flavor, &Args::default()),
                ThisCopy::Test
            );
        }
    }

    /// The installed copy can never come up without its hotkeys or its
    /// updater, whatever it was started with; a test copy keeps today's
    /// flags, so the owner's trial copy (`--hotkeys --minimized` on a data
    /// folder of its own) behaves exactly as before.
    #[test]
    fn the_installed_copy_always_takes_hotkeys_and_updates() {
        for line in PLAIN {
            let args = args(line);
            let copy = ThisCopy::decide(&args, || true);
            assert!(copy.hotkeys(&args), "{line}");
            assert!(copy.updates(&args), "{line}");
            assert!(copy.start_options(&args).pre_rebrand_migration, "{line}");
        }
        for (line, hotkeys, updates) in [
            (r"Scribe.exe --data-dir C:\trial", false, false),
            (
                r"Scribe.exe --data-dir C:\trial --hotkeys --minimized",
                true,
                false,
            ),
            (r"Scribe.exe --data-dir C:\trial --updates", false, true),
            (
                r"Scribe.exe --data-dir C:\trial --hotkeys --updates",
                true,
                true,
            ),
            ("Scribe.exe --proof-screen", false, false),
        ] {
            let args = args(line);
            let copy = ThisCopy::decide(&args, || true);
            assert_eq!(copy, ThisCopy::Test, "{line}");
            assert_eq!(copy.hotkeys(&args), hotkeys, "{line}");
            assert_eq!(copy.updates(&args), updates, "{line}");
            assert_eq!(
                copy.start_options(&args).pre_rebrand_migration,
                updates,
                "{line}"
            );
        }
    }

    /// The installed copy sends as Scribe (the identifier the Tauri app
    /// sends as, which is the Start menu shortcut's AppUserModelID); a test
    /// copy never does.
    #[test]
    fn only_the_installed_copy_sends_notifications_as_scribe() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let installed = ThisCopy::Installed.notification_sender(flavor);
            assert_eq!(installed.app_user_model_id(), Some(flavor.identifier()));
            assert_eq!(installed.identifier(), flavor.identifier());
            assert_eq!(installed.name(), flavor.identifier());

            let test = ThisCopy::Test.notification_sender(flavor);
            assert_eq!(test.app_user_model_id(), None);
            for scribe in [Flavor::Stable, Flavor::Dev] {
                assert_ne!(test.identifier(), scribe.identifier());
            }
        }
        // The identifiers in tauri.conf.json and tauri.dev-flavor.conf.json,
        // which the installer gives the Start menu shortcut.
        assert_eq!(
            ThisCopy::Installed
                .notification_sender(Flavor::Stable)
                .app_user_model_id(),
            Some("com.natkins.scribe")
        );
        assert_eq!(
            ThisCopy::Installed
                .notification_sender(Flavor::Dev)
                .app_user_model_id(),
            Some("com.natkins.scribe.dev")
        );
    }
}
