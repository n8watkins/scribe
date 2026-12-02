//! Desktop notifications, replacing `tauri-plugin-notification` 2.8.1
//! (Phase 2 step 5, docs/NATIVE-PHASE2.md).
//!
//! The plugin was a thin layer over `notify-rust`, and so is this, with the
//! plugin's sender rules, so a notification keeps Scribe's name and icon and
//! the user's notification settings for Scribe still apply:
//!
//! - Windows: a toast whose sender is the app identifier (the
//!   AppUserModelID the installer puts on the Start menu shortcut, which is
//!   what gives the toast the app's name and icon), set only when the program
//!   is not under `target\debug` or `target\release` (`desktop.rs:506`-`:517`).
//!   A build run from those folders has no shortcut; its toast is sent as
//!   PowerShell's, which Windows knows, instead of as a sender it has no
//!   record of (Windows drops such a toast without an error; N8 Tray's toast
//!   work, `n8tray-platform/src/win/toast.rs`, found the same).
//! - macOS: `notify_rust::set_application(identifier)`, which only makes the
//!   notification come from the app (`desktop.rs:518`-`:524`; the plugin's
//!   "Terminal while developing" case is left out, since Scribe's development
//!   runs are not packaged).
//! - Linux: the Desktop Notifications D-Bus call, sent on one connection kept
//!   open for the life of the process, because servers like GNOME's close a
//!   notification once the connection that sent it goes away
//!   (`desktop.rs:540`-`:600`). The plugin read clicks and actions on that
//!   connection too; Scribe's notifications have none, so nothing listens.
//!
//! Showing never waits for the user: [`show`] hands the work to a thread of
//! its own, as the plugin did (`desktop.rs:435`-`:441`), and writes what came
//! of it to the log (the Windows end-to-end job reads that line).

use std::path::Path;

/// The title and the fields the plugin built every notification with
/// (`desktop.rs:491`-`:503`): a summary, a body and the automatic icon.
fn build(title: &str, body: &str) -> notify_rust::Notification {
    let mut notification = notify_rust::Notification::new();
    notification.body(body);
    notification.summary(title);
    notification.auto_icon();
    notification
}

/// Who the notification is from: the app identifier, and whether this
/// program is an installed copy (one the installer's shortcut points at).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    identifier: String,
    installed: bool,
}

impl Sender {
    pub fn new(identifier: &str, installed: bool) -> Self {
        Self {
            identifier: identifier.to_string(),
            installed,
        }
    }

    /// The sender for the running copy. A program that cannot name its own
    /// path is not treated as an installed copy.
    pub fn for_this_app(identifier: &str) -> Self {
        let installed = std::env::current_exe()
            .map(|exe| is_installed(&exe, std::path::MAIN_SEPARATOR))
            .unwrap_or(false);
        Self::new(identifier, installed)
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn installed(&self) -> bool {
        self.installed
    }

    /// The Windows AppUserModelID of the toast: the identifier for an
    /// installed copy, nothing (PowerShell's) for a build run from its target
    /// folder.
    pub fn app_user_model_id(&self) -> Option<&str> {
        self.installed.then_some(self.identifier.as_str())
    }

    /// Who the log says the notification is from: the identifier, or
    /// `PowerShell` for a Windows build run from its target folder. Only
    /// Windows has the second case.
    pub fn name(&self) -> String {
        if cfg!(windows) && !self.installed {
            "PowerShell".to_string()
        } else {
            self.identifier.clone()
        }
    }
}

/// The plugin's test for "not an installed copy": the folder holding the
/// program ends with `target<sep>debug` or `target<sep>release`
/// (`desktop.rs:508`-`:513`, a text comparison with the system's separator).
fn is_installed(exe: &Path, separator: char) -> bool {
    let Some(folder) = exe.parent() else {
        return false;
    };
    let folder = folder.display().to_string();
    let build_folder =
        |profile: &str| folder.ends_with(&format!("{separator}target{separator}{profile}"));
    !(build_folder("debug") || build_folder("release"))
}

/// Shows a notification from `sender`. Returns once it is handed to its own
/// thread, not when it is on screen; what came of it is logged.
pub fn show(sender: &Sender, title: &str, body: &str) -> Result<(), String> {
    let notification = prepare(sender, title, body);
    let title = title.to_string();
    let sender = sender.name();
    std::thread::Builder::new()
        .name("notification".into())
        .spawn(move || match send(&notification) {
            Ok(()) => log::info!("Showed the \"{title}\" notification as {sender}"),
            Err(error) => log::warn!("Could not show the \"{title}\" notification: {error}"),
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// [`show`], then waits up to `limit` for the notification to be handed to
/// the system, for a process about to exit (safe mode exits for an update's
/// setup right after). Returns whether it was sent in time.
pub fn show_and_wait(sender: &Sender, title: &str, body: &str, limit: std::time::Duration) -> bool {
    let notification = prepare(sender, title, body);
    let title = title.to_string();
    let sender = sender.name();
    let (sent, finished) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("notification".into())
        .spawn(move || {
            match send(&notification) {
                Ok(()) => log::info!("Showed the \"{title}\" notification as {sender}"),
                Err(error) => log::warn!("Could not show the \"{title}\" notification: {error}"),
            }
            let _ = sent.send(());
        });
    spawned.is_ok() && finished.recv_timeout(limit).is_ok()
}

/// The notification as it is sent, with the platform's sender set.
fn prepare(sender: &Sender, title: &str, body: &str) -> notify_rust::Notification {
    #[allow(unused_mut)]
    let mut notification = build(title, body);
    #[cfg(windows)]
    if let Some(id) = sender.app_user_model_id() {
        notification.app_id(id);
    }
    #[cfg(target_os = "macos")]
    {
        // Already set after the first call, which is fine.
        let _ = notify_rust::set_application(sender.identifier());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = sender;
    notification
}

#[cfg(any(windows, target_os = "macos"))]
fn send(notification: &notify_rust::Notification) -> Result<(), String> {
    notification
        .show()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn send(notification: &notify_rust::Notification) -> Result<(), String> {
    linux::notify(notification)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Scribe ships for Windows, macOS and Linux only.
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn send(_notification: &notify_rust::Notification) -> Result<(), String> {
    Err("notifications are not supported on this system".to_string())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        collections::HashMap,
        sync::{Mutex, PoisonError},
    };

    /// The bus name, object path and interface of the Desktop Notifications
    /// Specification (`desktop.rs:541`-`:546`).
    pub(super) const BUS: (&str, &str, &str) = (
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    );

    /// The one session connection every notification is sent on. It is made
    /// when the first one is shown and kept, so a server that ties a
    /// notification to its sender's connection keeps showing it.
    static CONNECTION: Mutex<Option<zbus::blocking::Connection>> = Mutex::new(None);

    pub(super) fn notify(notification: &notify_rust::Notification) -> zbus::Result<u32> {
        let mut held = CONNECTION.lock().unwrap_or_else(PoisonError::into_inner);
        let connection = match held.as_ref() {
            Some(connection) => connection.clone(),
            None => {
                let connection = zbus::blocking::Connection::session()?;
                *held = Some(connection.clone());
                connection
            }
        };
        drop(held);
        let (destination, path, interface) = BUS;
        let hints: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
        let reply = connection.call_method(
            Some(destination),
            path,
            Some(interface),
            "Notify",
            &arguments(notification, hints),
        );
        match reply {
            Ok(reply) => reply.body().deserialize(),
            Err(error) => {
                // A connection the bus has dropped (the session restarted)
                // would fail every later notification too: forget it, so the
                // next one connects again.
                if matches!(error, zbus::Error::InputOutput(_)) {
                    *CONNECTION.lock().unwrap_or_else(PoisonError::into_inner) = None;
                }
                Err(error)
            }
        }
    }

    /// The arguments of the `Notify` call, in the order and with the values
    /// the plugin sent (`desktop.rs:573`-`:588`): the application name, no
    /// notification to replace, the icon, the summary, the body, no actions,
    /// no hints and the server's default timeout.
    type Arguments<'a> = (
        &'a str,
        u32,
        &'a str,
        &'a str,
        &'a str,
        &'a Vec<String>,
        HashMap<&'a str, zbus::zvariant::Value<'a>>,
        i32,
    );

    pub(super) fn arguments<'a>(
        notification: &'a notify_rust::Notification,
        hints: HashMap<&'a str, zbus::zvariant::Value<'a>>,
    ) -> Arguments<'a> {
        (
            &notification.appname,
            0u32,
            &notification.icon,
            &notification.summary,
            &notification.body,
            &notification.actions,
            hints,
            -1i32,
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The plugin sent exactly this call; a changed order or value reaches
        /// the user's notification server differently.
        #[test]
        fn the_notify_call_is_the_plugins() {
            let notification = super::super::build("Scribe didn't paste", "Copied instead.");
            let (appname, replaces, icon, summary, body, actions, hints, timeout) =
                arguments(&notification, HashMap::new());
            assert_eq!(appname, notification.appname);
            assert_eq!(replaces, 0);
            // `auto_icon` names the icon after the program.
            assert_eq!(icon, notification.appname);
            assert_eq!(summary, "Scribe didn't paste");
            assert_eq!(body, "Copied instead.");
            assert!(actions.is_empty());
            assert!(hints.is_empty());
            assert_eq!(timeout, -1);
        }

        #[test]
        fn the_bus_is_the_notification_servers() {
            assert_eq!(BUS.0, "org.freedesktop.Notifications");
            assert_eq!(BUS.1, "/org/freedesktop/Notifications");
            assert_eq!(BUS.2, "org.freedesktop.Notifications");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn exe(folder: &str) -> PathBuf {
        PathBuf::from(format!("{folder}/Scribe.exe"))
    }

    /// `desktop.rs:508`-`:513` (tauri-plugin-notification 2.8.1): an exe in a
    /// folder ending `target<sep>debug` or `target<sep>release` is a build
    /// run from its target folder; any other is an installed copy.
    #[test]
    fn a_build_in_its_target_folder_is_not_an_installed_copy() {
        for (folder, separator, installed) in [
            (r"C:\Users\me\scribe\target\debug", '\\', false),
            (r"C:\Users\me\scribe\target\release", '\\', false),
            (r"C:\Users\me\AppData\Local\Scribe", '\\', true),
            (r"C:\Program Files\Scribe", '\\', true),
            // Only those two profile names, and only as the last two parts.
            (r"C:\Users\me\scribe\target\debug\deps", '\\', true),
            (r"C:\Users\me\scribe\target\release-lto", '\\', true),
            (r"C:\Users\me\scribe\target", '\\', true),
            (r"C:\Users\me\target\other\debug", '\\', true),
            ("/home/me/scribe/target/debug", '/', false),
            ("/home/me/scribe/target/release", '/', false),
            ("/opt/scribe", '/', true),
            ("/Applications/Scribe.app/Contents/MacOS", '/', true),
            // The separator is the system's: a path of the other kind is
            // not a build folder there.
            (r"C:\Users\me\scribe\target\debug", '/', true),
        ] {
            assert_eq!(
                is_installed(&exe(folder), separator),
                installed,
                "{folder} with {separator}"
            );
        }
    }

    #[test]
    fn only_an_installed_copy_sends_as_the_app() {
        // The identifiers in tauri.conf.json and tauri.dev-flavor.conf.json.
        let installed = Sender::new("com.natkins.scribe", true);
        assert_eq!(installed.app_user_model_id(), Some("com.natkins.scribe"));
        assert_eq!(installed.name(), "com.natkins.scribe");
        let build = Sender::new("com.natkins.scribe.dev", false);
        assert_eq!(build.app_user_model_id(), None);
        assert_eq!(build.identifier(), "com.natkins.scribe.dev");
        assert!(!build.installed());
        // The log names PowerShell as the sender only where that is true.
        let expected = if cfg!(windows) {
            "PowerShell"
        } else {
            "com.natkins.scribe.dev"
        };
        assert_eq!(build.name(), expected);
    }

    #[test]
    fn the_running_copy_has_a_sender_named_after_the_identifier() {
        let sender = Sender::for_this_app("com.natkins.scribe.dev");
        assert_eq!(sender.identifier(), "com.natkins.scribe.dev");
    }

    /// What every notification is made of (`desktop.rs:491`-`:503`).
    #[test]
    fn a_notification_has_a_summary_a_body_and_the_automatic_icon() {
        let notification = build("Scribe didn't paste", "You switched windows.");
        assert_eq!(notification.summary, "Scribe didn't paste");
        assert_eq!(notification.body, "You switched windows.");
        assert_eq!(notification.icon, notification.appname);
        assert!(!notification.icon.is_empty());
    }
}
