//! Writing, removing and reading the sign-in entry, replacing
//! `tauri-plugin-autostart` 2.7.0 and the `auto-launch` 0.6.0 under it
//! (Phase 2 step 3, docs/NATIVE-PHASE2.md). The rules (what to write and
//! when, and how an existing entry is classified) stay in
//! `scribe_core::autostart`; this is only the mechanism.
//!
//! The entry is where and how the plugin wrote it, so an entry an older
//! release wrote is found, kept and removed by this code, and the other way
//! round:
//!
//! - Windows: the `Run` value named after the product under
//!   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, and the
//!   `StartupApproved\Run` value of the same name set to "on" when that key
//!   exists (`auto-launch` `windows.rs:6`-`:12`, `:74`-`:98`). Removing the
//!   entry removes only the `Run` value (`:133`-`:144`).
//! - Linux: `~/.config/autostart/<name>.desktop` (`linux.rs:45`-`:66`,
//!   `:217`-`:232`, `:258`-`:264`; the plugin takes the home folder, not
//!   `$XDG_CONFIG_HOME`), or the AppImage when Scribe runs from one
//!   (`tauri-plugin-autostart` `lib.rs:258`-`:267`).
//! - macOS: the LaunchAgent `~/Library/LaunchAgents/<name>.plist`
//!   (`macos.rs:114`-`:130`, `:239`-`:251`, `:262`-`:310`), pointing at the
//!   canonical executable (`lib.rs:238`-`:256`).
//!
//! Differences from the plugin, on purpose:
//!
//! - The Windows value is written quoted, `"<exe>" --minimized`; the plugin's
//!   was `<exe> --minimized`, which Windows resolves by guessing at the first
//!   space when the user folder has one. An unquoted entry that is already
//!   there is read as before and is left alone until the user switches
//!   "Launch at startup" off and on.
//! - The Windows entry is only ever written under `HKCU`. The plugin tried
//!   `HKLM` first and fell back to `HKCU` on "access denied", so only an
//!   elevated Scribe wrote the machine-wide place, where Scribe's own rules
//!   (which read `HKCU`) never looked. Reading and removing still cover both.
//! - A Linux `Exec=` path with a space or another reserved character is quoted
//!   and escaped as the Desktop Entry specification says; the plugin wrote it
//!   bare, so such a path did not start. Plain paths are unchanged.
//! - Text written into a plist is escaped for XML (the plugin's was not, so a
//!   `&` in a path wrote a file macOS could not read).
//!
//! The entry's name is the product name (`Scribe`, `Scribe Dev`), so the two
//! flavors never write each other's entry.
//!
//! The Windows values are reached through [`RunKeys`]: the real registry
//! (`UserRunKeys`, Windows only) or [`MemoryRunKeys`], a fake that never
//! touches the registry, so the rules are tested on every system.
//! [`SignInEntry`] is the native shell's entry on top of it: the same value
//! the Tauri app writes, never removed when it starts another program.

use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use scribe_core::autostart::{classify, Kind};

/// What to write: the entry's name (`Flavor::product_name()`), the program it
/// starts and the arguments it starts it with (`SIGN_IN_FLAG` on Windows,
/// none elsewhere).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub exe: String,
    pub args: Vec<String>,
}

impl Entry {
    pub fn new(name: &str, exe: &str, args: &[&str]) -> Self {
        Self {
            name: name.to_string(),
            exe: exe.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    /// The entry for the running copy, as the plugin resolved it: this
    /// executable; on Linux the AppImage when Scribe runs from one; on macOS
    /// the canonical path.
    pub fn for_this_app(name: &str, args: &[&str]) -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        #[cfg(target_os = "macos")]
        let exe = exe.canonicalize()?;
        #[cfg(target_os = "linux")]
        let exe = std::env::var_os("APPIMAGE")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .unwrap_or(exe);
        let exe: PathBuf = exe;
        Ok(Self::new(name, &exe.display().to_string(), args))
    }
}

/// Whether the entry is there and, on Windows, switched on in Windows' Startup
/// apps list.
pub fn is_enabled(entry: &Entry) -> io::Result<bool> {
    imp::is_enabled(entry)
}

/// Writes the entry (replacing one of the same name).
pub fn enable(entry: &Entry) -> io::Result<()> {
    imp::enable(entry)
}

/// Removes the entry; there being none is not an error.
pub fn disable(entry: &Entry) -> io::Result<()> {
    imp::disable(entry)
}

/// The 12 bytes Windows' Startup apps list stores for "on".
pub const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// One Windows user's sign-in values: the `Run` values under
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, and the values
/// Windows' Startup apps list keeps beside them under
/// `...\Explorer\StartupApproved\Run`. `UserRunKeys` is the real registry
/// (Windows only); [`MemoryRunKeys`] is a fake for tests.
pub trait RunKeys: Send + Sync {
    /// The `Run` value called `name`, or `None` when there is none.
    fn command(&self, name: &str) -> io::Result<Option<String>>;
    /// The Startup apps list's value for `name`, or `None` when there is none.
    fn approved(&self, name: &str) -> io::Result<Option<Vec<u8>>>;
    /// Writes the `Run` value (replacing one of the same name).
    fn set_command(&self, name: &str, command: &str) -> io::Result<()>;
    /// Writes the Startup apps list's value, only when Windows has made that
    /// list's key; without it, does nothing.
    fn set_approved_if_listed(&self, name: &str, value: &[u8]) -> io::Result<()>;
    /// Removes the `Run` value; there being none is not an error.
    fn remove_command(&self, name: &str) -> io::Result<()>;
}

/// Writes the Windows entry through `keys`: the quoted `Run` value, and
/// "on" in Windows' Startup apps list when that list has a key (as the
/// plugin did). What [`enable`] does on Windows.
pub fn enable_with(keys: &dyn RunKeys, entry: &Entry) -> io::Result<()> {
    keys.set_command(&entry.name, &windows_command(entry))?;
    keys.set_approved_if_listed(&entry.name, &APPROVED_ON)
}

/// A [`RunKeys`] held in memory, for tests: it never touches the registry.
/// Clones share the same values, so a test keeps one to look at what the
/// code under test wrote through another. Names compare exactly (the
/// registry ignores case).
#[derive(Clone, Default)]
pub struct MemoryRunKeys {
    inner: Arc<Mutex<Memory>>,
}

#[derive(Default)]
struct Memory {
    run: BTreeMap<String, String>,
    /// `None` until Windows has made the Startup apps list's key.
    approved: Option<BTreeMap<String, Vec<u8>>>,
}

impl MemoryRunKeys {
    /// No values, and no Startup apps list key (a user who never opened it).
    pub fn new() -> Self {
        Self::default()
    }

    /// No values, with the Startup apps list's key there (most PCs).
    pub fn with_startup_list() -> Self {
        let keys = Self::default();
        keys.memory().approved = Some(BTreeMap::new());
        keys
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Puts a `Run` value there as another program (the Tauri app) left it.
    pub fn put_command(&self, name: &str, command: &str) {
        self.memory().run.insert(name.into(), command.into());
    }

    /// Puts a Startup apps list value there as Windows wrote it (making the
    /// list's key when there was none).
    pub fn put_approved(&self, name: &str, value: &[u8]) {
        self.memory()
            .approved
            .get_or_insert_with(BTreeMap::new)
            .insert(name.into(), value.to_vec());
    }

    /// Every `Run` value, by name.
    pub fn commands(&self) -> BTreeMap<String, String> {
        self.memory().run.clone()
    }
}

impl RunKeys for MemoryRunKeys {
    fn command(&self, name: &str) -> io::Result<Option<String>> {
        Ok(self.memory().run.get(name).cloned())
    }

    fn approved(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        Ok(self
            .memory()
            .approved
            .as_ref()
            .and_then(|list| list.get(name).cloned()))
    }

    fn set_command(&self, name: &str, command: &str) -> io::Result<()> {
        self.memory().run.insert(name.into(), command.into());
        Ok(())
    }

    fn set_approved_if_listed(&self, name: &str, value: &[u8]) -> io::Result<()> {
        if let Some(list) = self.memory().approved.as_mut() {
            list.insert(name.into(), value.to_vec());
        }
        Ok(())
    }

    fn remove_command(&self, name: &str) -> io::Result<()> {
        self.memory().run.remove(name);
        Ok(())
    }
}

/// The native shell's sign-in entry: the `Run` value named after the
/// product (`Scribe`, `Scribe Dev`), the same value the Tauri app writes,
/// starting this copy with the sign-in flag. One value per flavor, so
/// turning it on over the Tauri app's entry replaces that entry and never
/// adds a second one.
///
/// It never removes a value that starts another program that exists:
/// turning it off removes the value when it starts this executable (with
/// any arguments, quoted or not, any case) or a program that no longer
/// exists (as the Tauri app does, `scribe_core::autostart::entry_for_toggle`),
/// and leaves another existing copy's entry where it is.
///
/// A refused entry ([`SignInEntry::refused`]) reads as off and refuses to
/// write or remove anything, with the reason; the native shell uses one
/// whenever it is not the installed copy.
pub struct SignInEntry {
    state: SignIn,
}

/// Whether a program path names a file; [`SignInEntry::with_program_check`]
/// replaces it in tests, where the paths are invented.
type ProgramExists = Box<dyn Fn(&str) -> bool + Send + Sync>;

enum SignIn {
    Allowed {
        entry: Entry,
        keys: Box<dyn RunKeys>,
        program_exists: ProgramExists,
    },
    Refused(String),
}

impl SignInEntry {
    /// The entry `entry`, kept in `keys`.
    pub fn new(entry: Entry, keys: impl RunKeys + 'static) -> Self {
        Self {
            state: SignIn::Allowed {
                entry,
                keys: Box::new(keys),
                program_exists: Box::new(|path| std::path::Path::new(path).is_file()),
            },
        }
    }

    /// The same entry, deciding whether another entry's program still
    /// exists with `exists` instead of the file system (for tests).
    pub fn with_program_check(
        mut self,
        exists: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Self {
        if let SignIn::Allowed { program_exists, .. } = &mut self.state {
            *program_exists = Box::new(exists);
        }
        self
    }

    /// An entry that is never read, written or removed, and says why.
    pub fn refused(reason: impl Into<String>) -> Self {
        Self {
            state: SignIn::Refused(reason.into()),
        }
    }

    /// Whether this copy may read and write its entry.
    pub fn is_allowed(&self) -> bool {
        matches!(self.state, SignIn::Allowed { .. })
    }

    /// Whether the system starts this copy at sign-in: the value is there,
    /// starts this executable, and Windows' Startup apps switch is not off.
    /// Another program's value under the same name is not this copy's, so
    /// it reads as off. A refused entry reads as off.
    pub fn is_enabled(&self) -> io::Result<bool> {
        let SignIn::Allowed { entry, keys, .. } = &self.state else {
            return Ok(false);
        };
        let Some(command) = keys.command(&entry.name)? else {
            return Ok(false);
        };
        let approved = keys.approved(&entry.name)?;
        let registration = classify(Some(&command), approved.as_deref(), &entry.exe, |_| true);
        Ok(starts_this_copy(registration.kind) && registration.on)
    }

    /// Writes the entry for this copy, replacing whatever value had its name.
    pub fn enable(&self) -> io::Result<()> {
        match &self.state {
            SignIn::Allowed { entry, keys, .. } => enable_with(keys.as_ref(), entry),
            SignIn::Refused(reason) => Err(io::Error::other(reason.clone())),
        }
    }

    /// Removes the entry when it starts this executable or a program that no
    /// longer exists; a value that starts another existing program is left
    /// alone (that is not an error). There being no value is not an error
    /// either.
    pub fn disable(&self) -> io::Result<()> {
        let (entry, keys, program_exists) = match &self.state {
            SignIn::Allowed {
                entry,
                keys,
                program_exists,
            } => (entry, keys, program_exists),
            SignIn::Refused(reason) => return Err(io::Error::other(reason.clone())),
        };
        let Some(command) = keys.command(&entry.name)? else {
            return Ok(());
        };
        let registration = classify(Some(&command), None, &entry.exe, |path| {
            program_exists(path)
        });
        if starts_this_copy(registration.kind) || registration.kind == Kind::Broken {
            keys.remove_command(&entry.name)
        } else {
            log::info!(
                "Left the sign-in entry {:?} in place: it starts another program",
                entry.name
            );
            Ok(())
        }
    }
}

/// An entry of this copy: with the sign-in flag or without it.
fn starts_this_copy(kind: Kind) -> bool {
    matches!(kind, Kind::Current | Kind::Outdated)
}

// The text of each system's entry. Plain functions on every system, so the
// byte-for-byte tests run everywhere; each is used by its own system.

/// The Windows `Run` value: the quoted program and its arguments.
fn windows_command(entry: &Entry) -> String {
    let mut command = format!("\"{}\"", entry.exe);
    for arg in &entry.args {
        command.push(' ');
        command.push_str(arg);
    }
    command
}

/// The program in a `.desktop` `Exec=` line. A plain path is written as
/// `auto-launch` wrote it; one with a space or another reserved character is
/// quoted and escaped as the Desktop Entry specification says (the plugin
/// wrote it bare, so a path with a space did not start).
#[allow(dead_code)]
fn desktop_exec(path: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    if !path.chars().any(|c| RESERVED.contains(c)) {
        return path.to_string();
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            // Escaped inside quotes, then the backslash itself doubled for
            // the file's own string escaping.
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The Linux `.desktop` file (`auto-launch` `linux.rs:217`-`:232`, with its
/// trailing space after `Exec=<path>` when there are no arguments).
#[allow(dead_code)]
fn desktop_file(entry: &Entry) -> String {
    format!(
        "[Desktop Entry]\n\
        Type=Application\n\
        Version=1.0\n\
        Name={}\n\
        Comment={} startup script\n\
        Exec={} {}\n\
        StartupNotify=false\n\
        Terminal=false",
        entry.name,
        entry.name,
        desktop_exec(&entry.exe),
        entry.args.join(" ")
    )
}

/// The macOS LaunchAgent (`auto-launch` `macos.rs:262`-`:310`, with no bundle
/// identifiers and no extra configuration, as the plugin passes them).
#[allow(dead_code)]
fn launch_agent(entry: &Entry) -> String {
    let section = std::iter::once(&entry.exe)
        .chain(entry.args.iter())
        .map(|argument| format!("<string>{}</string>", xml_escape(argument)))
        .collect::<String>();
    format!(
        "{}\n{}\n\
        <plist version=\"1.0\">\n  \
        <dict>\n  \
            <key>Label</key>\n  \
            <string>{}</string>\n  \
            <key>AssociatedBundleIdentifiers</key>\n  \
            <array></array>\n  \
            <key>ProgramArguments</key>\n  \
            <array>{}</array>\n  \
            <key>RunAtLoad</key>\n  \
            <true/>\n  \
            </dict>\n\
        </plist>",
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#,
        xml_escape(&entry.name),
        section,
    )
}

#[allow(dead_code)]
fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(windows)]
pub use imp::UserRunKeys;

#[cfg(windows)]
mod imp {
    #[cfg(test)]
    use super::APPROVED_ON;
    use super::{enable_with, Entry, RunKeys};
    use std::io;
    use windows_registry::{Key, CURRENT_USER, LOCAL_MACHINE};

    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    /// The current user's real `Run` and Startup apps list values (`HKCU`
    /// only), at [`UserRunKeys::system`]'s places or, in tests, under a key
    /// of the test's own.
    pub struct UserRunKeys {
        run: String,
        approved: String,
    }

    impl UserRunKeys {
        /// The real places, `HKCU\...\CurrentVersion\Run` and
        /// `...\Explorer\StartupApproved\Run`.
        pub fn system() -> Self {
            Self::at(&Places::system())
        }

        fn at(places: &Places) -> Self {
            Self {
                run: places.run.to_string(),
                approved: places.approved.to_string(),
            }
        }
    }

    impl RunKeys for UserRunKeys {
        fn command(&self, name: &str) -> io::Result<Option<String>> {
            match CURRENT_USER
                .open(&self.run)
                .and_then(|key| key.get_string(name))
            {
                Ok(command) => Ok(Some(command)),
                Err(error) if is_not_found(&error) => Ok(None),
                Err(error) => Err(io_error(error)),
            }
        }

        fn approved(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
            match CURRENT_USER
                .open(&self.approved)
                .and_then(|key| key.get_value(name))
            {
                Ok(value) => Ok(Some(value.to_vec())),
                Err(error) if is_not_found(&error) => Ok(None),
                Err(error) => Err(io_error(error)),
            }
        }

        fn set_command(&self, name: &str, command: &str) -> io::Result<()> {
            CURRENT_USER
                .create(&self.run)
                .and_then(|key| key.set_string(name, command))
                .map_err(io_error)
        }

        fn set_approved_if_listed(&self, name: &str, value: &[u8]) -> io::Result<()> {
            // Windows' own switch: set only when its key exists, as before.
            match CURRENT_USER.options().write().open(&self.approved) {
                Ok(key) => key
                    .set_bytes(name, windows_registry::Type::Bytes, value)
                    .map_err(io_error),
                Err(error) if is_not_found(&error) => Ok(()),
                Err(error) => Err(io_error(error)),
            }
        }

        fn remove_command(&self, name: &str) -> io::Result<()> {
            match CURRENT_USER
                .options()
                .write()
                .open(&self.run)
                .and_then(|key| key.remove_value(name))
            {
                Ok(()) => Ok(()),
                Err(error) if is_not_found(&error) => Ok(()),
                Err(error) => Err(io_error(error)),
            }
        }
    }

    /// Where the entry lives. [`Places::system`] is the real place; the tests
    /// use a key of their own.
    pub struct Places<'a> {
        pub run: &'a str,
        pub approved: &'a str,
        /// Whether `HKLM` is read and cleaned too, as the plugin did.
        pub machine_wide: bool,
    }

    impl Places<'static> {
        pub fn system() -> Self {
            Self {
                run: RUN,
                approved: APPROVED,
                machine_wide: true,
            }
        }
    }

    // `HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)` and `(ERROR_ACCESS_DENIED)`.
    fn is_not_found(error: &windows_result::Error) -> bool {
        error.code().0 == 0x8007_0002_u32 as i32
    }

    fn is_denied(error: &windows_result::Error) -> bool {
        error.code().0 == 0x8007_0005_u32 as i32
    }

    fn io_error(error: windows_result::Error) -> io::Error {
        io::Error::other(error.to_string())
    }

    fn roots(places: &Places) -> Vec<&'static Key> {
        if places.machine_wide {
            vec![LOCAL_MACHINE, CURRENT_USER]
        } else {
            vec![CURRENT_USER]
        }
    }

    pub fn enable(entry: &Entry) -> io::Result<()> {
        enable_in(entry, &Places::system())
    }

    pub fn disable(entry: &Entry) -> io::Result<()> {
        disable_in(entry, &Places::system())
    }

    pub fn is_enabled(entry: &Entry) -> io::Result<bool> {
        is_enabled_in(entry, &Places::system())
    }

    pub fn enable_in(entry: &Entry, places: &Places) -> io::Result<()> {
        enable_with(&UserRunKeys::at(places), entry)
    }

    pub fn disable_in(entry: &Entry, places: &Places) -> io::Result<()> {
        let mut targets = vec![(CURRENT_USER, false)];
        if places.machine_wide {
            targets.insert(0, (LOCAL_MACHINE, true));
        }
        for (root, is_machine) in targets {
            let removed = root
                .options()
                .write()
                .open(places.run)
                .and_then(|key| key.remove_value(&entry.name));
            match removed {
                Ok(()) => {}
                Err(error) if is_not_found(&error) => {}
                // A machine-wide value Scribe cannot touch is not the entry
                // this copy wrote.
                Err(error) if is_denied(&error) && is_machine => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        Ok(())
    }

    pub fn is_enabled_in(entry: &Entry, places: &Places) -> io::Result<bool> {
        let mut registered = false;
        for root in roots(places) {
            match root
                .open(places.run)
                .and_then(|key| key.get_string(&entry.name))
            {
                Ok(_) => registered = true,
                Err(error) if is_not_found(&error) => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        if !registered {
            return Ok(false);
        }
        for root in roots(places) {
            match root
                .open(places.approved)
                .and_then(|key| key.get_value(&entry.name))
            {
                Ok(value) => {
                    let bytes: &[u8] = &value;
                    // The same rule as `scribe_core::autostart` (its
                    // `approved_is_on`): the first byte is even when the
                    // entry is on (02) and odd when it is off (03). The
                    // plugin tested the last eight bytes for zeros instead;
                    // Windows writes both together (02 and zeros, 03 and a
                    // timestamp), so they never differ on real values, and
                    // one rule keeps this answer the engine's.
                    if bytes.first().is_some_and(|first| first % 2 != 0) {
                        return Ok(false);
                    }
                }
                Err(error) if is_not_found(&error) => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        Ok(true)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::atomic::{AtomicU32, Ordering};

        /// A registry area of the test's own, removed when it ends:
        /// `HKCU\Software\ScribeTest\<pid>-<n>`, never the real entry.
        struct Area {
            root: String,
            run: String,
            approved: String,
        }

        impl Area {
            fn new() -> Self {
                static NEXT: AtomicU32 = AtomicU32::new(0);
                let root = format!(
                    r"Software\ScribeTest\{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::SeqCst)
                );
                Self {
                    run: format!(r"{root}\Run"),
                    approved: format!(r"{root}\Approved"),
                    root,
                }
            }

            fn places(&self) -> Places<'_> {
                Places {
                    run: &self.run,
                    approved: &self.approved,
                    machine_wide: false,
                }
            }

            fn run_value(&self, name: &str) -> Option<String> {
                CURRENT_USER
                    .open(&self.run)
                    .and_then(|key| key.get_string(name))
                    .ok()
            }

            fn approved_value(&self, name: &str) -> Option<Vec<u8>> {
                CURRENT_USER
                    .open(&self.approved)
                    .and_then(|key| key.get_value(name))
                    .ok()
                    .map(|value| value.to_vec())
            }
        }

        impl Drop for Area {
            fn drop(&mut self) {
                let _ = CURRENT_USER.remove_tree(&self.root);
            }
        }

        fn entry() -> Entry {
            Entry::new(
                "Scribe Test",
                r"C:\Users\A User\AppData\Local\Scribe\Scribe.exe",
                &["--minimized"],
            )
        }

        #[test]
        fn enable_writes_the_quoted_value_and_disable_removes_it() {
            let area = Area::new();
            let places = area.places();
            assert!(!is_enabled_in(&entry(), &places).unwrap());
            enable_in(&entry(), &places).unwrap();
            assert_eq!(
                area.run_value("Scribe Test").unwrap(),
                r#""C:\Users\A User\AppData\Local\Scribe\Scribe.exe" --minimized"#
            );
            assert!(is_enabled_in(&entry(), &places).unwrap());
            disable_in(&entry(), &places).unwrap();
            assert_eq!(area.run_value("Scribe Test"), None);
            assert!(!is_enabled_in(&entry(), &places).unwrap());
            // Removing what is not there is fine.
            disable_in(&entry(), &places).unwrap();
        }

        /// What `auto-launch` wrote: the unquoted command and, when Windows'
        /// list has the key, the 12-byte "on" value.
        #[test]
        fn an_entry_written_in_the_plugins_form_reads_as_enabled() {
            let area = Area::new();
            CURRENT_USER
                .create(&area.run)
                .unwrap()
                .set_string(
                    "Scribe Test",
                    r"C:\Users\A User\AppData\Local\Scribe\Scribe.exe --minimized",
                )
                .unwrap();
            assert!(is_enabled_in(&entry(), &area.places()).unwrap());
            CURRENT_USER
                .create(&area.approved)
                .unwrap()
                .set_bytes("Scribe Test", windows_registry::Type::Bytes, &APPROVED_ON)
                .unwrap();
            assert!(is_enabled_in(&entry(), &area.places()).unwrap());
        }

        #[test]
        fn windows_switch_off_reads_as_disabled_and_enable_switches_it_on() {
            let area = Area::new();
            let places = area.places();
            let approved = CURRENT_USER.create(&area.approved).unwrap();
            enable_in(&entry(), &places).unwrap();
            // Windows' list switched it off: a value with a non-zero tail.
            let off = [3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
            approved
                .set_bytes("Scribe Test", windows_registry::Type::Bytes, &off)
                .unwrap();
            assert!(!is_enabled_in(&entry(), &places).unwrap());
            enable_in(&entry(), &places).unwrap();
            assert_eq!(
                area.approved_value("Scribe Test").unwrap(),
                APPROVED_ON.to_vec()
            );
            assert!(is_enabled_in(&entry(), &places).unwrap());
        }

        /// Without Windows' list key, enable does not make one (as before).
        #[test]
        fn enable_leaves_windows_list_alone_when_it_has_no_key() {
            let area = Area::new();
            enable_in(&entry(), &area.places()).unwrap();
            assert_eq!(area.approved_value("Scribe Test"), None);
        }

        #[test]
        fn disable_removes_only_the_run_value() {
            let area = Area::new();
            let places = area.places();
            CURRENT_USER.create(&area.approved).unwrap();
            enable_in(&entry(), &places).unwrap();
            disable_in(&entry(), &places).unwrap();
            assert_eq!(
                area.approved_value("Scribe Test").unwrap(),
                APPROVED_ON.to_vec()
            );
        }

        #[test]
        fn another_entrys_value_is_not_touched() {
            let area = Area::new();
            let places = area.places();
            let dev = Entry::new(
                "Scribe Test Dev",
                r"C:\Dev\Scribe Dev.exe",
                &["--minimized"],
            );
            enable_in(&entry(), &places).unwrap();
            enable_in(&dev, &places).unwrap();
            disable_in(&entry(), &places).unwrap();
            assert_eq!(area.run_value("Scribe Test"), None);
            assert!(area.run_value("Scribe Test Dev").is_some());
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::{desktop_file, Entry};
    use std::{fs, io, path::Path, path::PathBuf};

    fn autostart_dir() -> io::Result<PathBuf> {
        // `dirs::home_dir()`, as the plugin: HOME, then the password database.
        let home = dirs::home_dir().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Failed to find home directory")
        })?;
        Ok(home.join(".config").join("autostart"))
    }

    fn file(dir: &Path, entry: &Entry) -> PathBuf {
        dir.join(format!("{}.desktop", entry.name))
    }

    pub fn enable(entry: &Entry) -> io::Result<()> {
        enable_in(&autostart_dir()?, entry)
    }

    pub fn disable(entry: &Entry) -> io::Result<()> {
        disable_in(&autostart_dir()?, entry)
    }

    pub fn is_enabled(entry: &Entry) -> io::Result<bool> {
        Ok(file(&autostart_dir()?, entry).exists())
    }

    pub fn enable_in(dir: &Path, entry: &Entry) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        fs::write(file(dir, entry), desktop_file(entry))
    }

    pub fn disable_in(dir: &Path, entry: &Entry) -> io::Result<()> {
        let path = file(dir, entry);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn entry() -> Entry {
            Entry::new("Scribe Test", "/opt/scribe-test/scribe", &[])
        }

        #[test]
        fn enable_writes_the_plugins_file_and_disable_removes_it() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join(".config").join("autostart");
            enable_in(&dir, &entry()).unwrap();
            let written = fs::read_to_string(dir.join("Scribe Test.desktop")).unwrap();
            // Byte for byte what `auto-launch` 0.6.0 wrote, including the
            // space after the path that an empty argument list leaves.
            assert_eq!(
                written,
                "[Desktop Entry]\nType=Application\nVersion=1.0\nName=Scribe Test\n\
                 Comment=Scribe Test startup script\nExec=/opt/scribe-test/scribe \n\
                 StartupNotify=false\nTerminal=false"
            );
            assert!(file(&dir, &entry()).exists());
            disable_in(&dir, &entry()).unwrap();
            assert!(!file(&dir, &entry()).exists());
            disable_in(&dir, &entry()).unwrap();
        }

        #[test]
        fn an_entry_written_in_the_plugins_form_is_read_and_replaced() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("autostart");
            fs::create_dir_all(&dir).unwrap();
            fs::write(file(&dir, &entry()), "[Desktop Entry]\nOld=1").unwrap();
            assert!(file(&dir, &entry()).exists());
            enable_in(&dir, &entry()).unwrap();
            assert!(fs::read_to_string(file(&dir, &entry()))
                .unwrap()
                .contains("Exec=/opt/scribe-test/scribe"));
        }

        #[test]
        fn the_two_flavors_keep_separate_files() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("autostart");
            let dev = Entry::new("Scribe Test Dev", "/opt/dev/scribe", &[]);
            enable_in(&dir, &entry()).unwrap();
            enable_in(&dir, &dev).unwrap();
            disable_in(&dir, &dev).unwrap();
            assert!(file(&dir, &entry()).exists());
            assert!(!file(&dir, &dev).exists());
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{launch_agent, Entry};
    use std::{fs, io, path::Path, path::PathBuf};

    fn agents_dir() -> io::Result<PathBuf> {
        let home = dirs::home_dir().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Failed to find home directory")
        })?;
        Ok(home.join("Library").join("LaunchAgents"))
    }

    fn file(dir: &Path, entry: &Entry) -> PathBuf {
        dir.join(format!("{}.plist", entry.name))
    }

    pub fn enable(entry: &Entry) -> io::Result<()> {
        enable_in(&agents_dir()?, entry)
    }

    pub fn disable(entry: &Entry) -> io::Result<()> {
        disable_in(&agents_dir()?, entry)
    }

    pub fn is_enabled(entry: &Entry) -> io::Result<bool> {
        Ok(file(&agents_dir()?, entry).exists())
    }

    pub fn enable_in(dir: &Path, entry: &Entry) -> io::Result<()> {
        // The plugin refused a program that is not there or not absolute.
        let exe = Path::new(&entry.exe);
        if !exe.exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("The app path {} does not exist", exe.display()),
            ));
        }
        if !exe.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("The app path {} is not absolute", exe.display()),
            ));
        }
        fs::create_dir_all(dir)?;
        fs::write(file(dir, entry), launch_agent(entry))
    }

    pub fn disable_in(dir: &Path, entry: &Entry) -> io::Result<()> {
        let path = file(dir, entry);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn enable_writes_the_launch_agent_and_disable_removes_it() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("Library").join("LaunchAgents");
            let exe = std::env::current_exe().unwrap().display().to_string();
            let entry = Entry::new("Scribe Test", &exe, &[]);
            enable_in(&dir, &entry).unwrap();
            assert_eq!(
                fs::read_to_string(file(&dir, &entry)).unwrap(),
                launch_agent(&entry)
            );
            assert!(file(&dir, &entry).exists());
            disable_in(&dir, &entry).unwrap();
            assert!(!file(&dir, &entry).exists());
        }

        #[test]
        fn a_missing_or_relative_program_is_refused() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("LaunchAgents");
            let missing = Entry::new("Scribe Test", "/no/such/program", &[]);
            assert!(enable_in(&dir, &missing).is_err());
            let relative = Entry::new("Scribe Test", "Cargo.toml", &[]);
            assert!(enable_in(&dir, &relative).is_err());
            assert!(!file(&dir, &missing).exists());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path with a space is quoted for `Exec=`, as the Desktop Entry
    /// specification says; a plain one is written bare, as the plugin did.
    #[test]
    fn the_exec_line_quotes_what_needs_it() {
        assert_eq!(desktop_exec("/opt/scribe/scribe"), "/opt/scribe/scribe");
        assert_eq!(
            desktop_exec("/opt/My Apps/scribe"),
            "\"/opt/My Apps/scribe\""
        );
        assert_eq!(desktop_exec("/o/a\"b$c`d"), "\"/o/a\\\\\"b\\\\$c\\\\`d\"");
        assert_eq!(desktop_exec("/o/a\\b c"), "\"/o/a\\\\\\\\b c\"");
        let entry = Entry::new("Scribe", "/opt/My Apps/scribe", &[]);
        assert!(desktop_file(&entry).contains("\nExec=\"/opt/My Apps/scribe\" \n"));
    }

    #[test]
    fn windows_command_quotes_the_program() {
        let entry = Entry::new("Scribe", r"C:\Users\A User\Scribe.exe", &["--minimized"]);
        assert_eq!(
            windows_command(&entry),
            r#""C:\Users\A User\Scribe.exe" --minimized"#
        );
        assert_eq!(
            windows_command(&Entry::new("Scribe", r"C:\Scribe.exe", &[])),
            r#""C:\Scribe.exe""#
        );
    }

    /// The text `auto-launch` 0.6.0's `build_launch_agent_plist` makes for the
    /// plugin's inputs (no bundle identifiers, no extra configuration),
    /// written out from its source, `macos.rs:288`-`:309`.
    #[test]
    fn the_launch_agent_is_the_plugins_plist() {
        let entry = Entry::new(
            "Scribe",
            "/Applications/Scribe.app/Contents/MacOS/Scribe",
            &[],
        );
        let expected = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
            <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
            <plist version=\"1.0\">\n  \
            <dict>\n  \
            <key>Label</key>\n  \
            <string>Scribe</string>\n  \
            <key>AssociatedBundleIdentifiers</key>\n  \
            <array></array>\n  \
            <key>ProgramArguments</key>\n  \
            <array><string>/Applications/Scribe.app/Contents/MacOS/Scribe</string></array>\n  \
            <key>RunAtLoad</key>\n  \
            <true/>\n  \
            </dict>\n\
            </plist>";
        assert_eq!(launch_agent(&entry), expected);
    }

    #[test]
    fn the_launch_agent_escapes_xml() {
        let entry = Entry::new("Scribe", "/Apps/A&B <x>/Scribe", &["--a"]);
        let plist = launch_agent(&entry);
        assert!(
            plist.contains("<string>/Apps/A&amp;B &lt;x&gt;/Scribe</string><string>--a</string>")
        );
    }

    // The native shell's entry, on the fake registry only: no test here
    // reads or writes the real one.

    /// Where the Tauri app installs, with a space in the user's folder.
    const TAURI_EXE: &str = r"C:\Users\A User\AppData\Local\Scribe\Scribe.exe";
    /// A native exe somewhere else, with spaces.
    const NATIVE_EXE: &str = r"C:\Program Files\Scribe Native\scribe-native.exe";

    /// The entry on the fake registry, where both invented exes exist and
    /// nothing else does.
    fn native(name: &str, exe: &str, keys: &MemoryRunKeys) -> SignInEntry {
        SignInEntry::new(Entry::new(name, exe, &["--minimized"]), keys.clone())
            .with_program_check(|path| path == TAURI_EXE || path == NATIVE_EXE)
    }

    #[test]
    fn enable_writes_the_quoted_path_with_spaces_and_disable_removes_it() {
        let keys = MemoryRunKeys::with_startup_list();
        let entry = native("Scribe", NATIVE_EXE, &keys);
        assert!(entry.is_allowed());
        assert!(!entry.is_enabled().unwrap());

        entry.enable().unwrap();
        assert_eq!(
            keys.commands(),
            BTreeMap::from([(
                "Scribe".to_string(),
                r#""C:\Program Files\Scribe Native\scribe-native.exe" --minimized"#.to_string()
            )])
        );
        assert_eq!(keys.approved("Scribe").unwrap(), Some(APPROVED_ON.to_vec()));
        assert!(entry.is_enabled().unwrap());

        entry.disable().unwrap();
        assert!(keys.commands().is_empty());
        assert!(!entry.is_enabled().unwrap());
        // Removing what is not there is fine.
        entry.disable().unwrap();
    }

    /// As the plugin did: Windows' list gets "on" only when it has a key.
    #[test]
    fn enable_leaves_the_startup_list_alone_when_it_has_no_key() {
        let keys = MemoryRunKeys::new();
        native("Scribe", NATIVE_EXE, &keys).enable().unwrap();
        assert_eq!(keys.approved("Scribe").unwrap(), None);
        assert!(native("Scribe", NATIVE_EXE, &keys).is_enabled().unwrap());
    }

    /// The Tauri app's entry, when the native exe replaced it in the same
    /// place: it is this copy's, in either form the Tauri app wrote (the
    /// plugin's unquoted one and today's quoted one), so it reads as on and
    /// turning it off removes it; turning it on rewrites the one value.
    #[test]
    fn the_tauri_apps_entry_for_the_same_exe_is_this_copys() {
        for left in [
            format!("{TAURI_EXE} --minimized"),
            format!("\"{TAURI_EXE}\" --minimized"),
        ] {
            let keys = MemoryRunKeys::with_startup_list();
            keys.put_command("Scribe", &left);
            let entry = native("Scribe", TAURI_EXE, &keys);
            assert!(entry.is_enabled().unwrap(), "{left}");

            entry.enable().unwrap();
            assert_eq!(
                keys.commands(),
                BTreeMap::from([("Scribe".to_string(), format!("\"{TAURI_EXE}\" --minimized"))]),
                "{left}"
            );

            entry.disable().unwrap();
            assert!(keys.commands().is_empty(), "{left}");
        }
    }

    /// The Tauri app's entry for another program: not this copy's, so it
    /// reads as off and turning it off leaves it exactly as it was; turning
    /// it on takes the name over, one value and no duplicate.
    #[test]
    fn the_tauri_apps_entry_for_another_exe_is_never_removed() {
        let keys = MemoryRunKeys::with_startup_list();
        let tauri = format!("\"{TAURI_EXE}\" --minimized");
        keys.put_command("Scribe", &tauri);
        let entry = native("Scribe", NATIVE_EXE, &keys);
        assert!(!entry.is_enabled().unwrap());

        entry.disable().unwrap();
        assert_eq!(
            keys.commands(),
            BTreeMap::from([("Scribe".to_string(), tauri.clone())])
        );

        entry.enable().unwrap();
        assert_eq!(
            keys.commands(),
            BTreeMap::from([(
                "Scribe".to_string(),
                format!("\"{NATIVE_EXE}\" --minimized")
            )])
        );
    }

    /// As the Tauri app: turning it off removes a value of this product's
    /// name whose program no longer exists (quoted or not, with or without
    /// the flag), and still never one that starts another existing program.
    #[test]
    fn an_entry_whose_program_is_gone_is_removed_when_turned_off() {
        let gone = r"C:\Users\A User\AppData\Local\Scribe\app.exe";
        for left in [
            format!("{gone} "),
            format!("{gone} --minimized"),
            format!("\"{gone}\" --minimized"),
        ] {
            let keys = MemoryRunKeys::with_startup_list();
            keys.put_command("Scribe", &left);
            let entry = native("Scribe", NATIVE_EXE, &keys);
            // Not this copy's, so it reads as off.
            assert!(!entry.is_enabled().unwrap(), "{left}");
            entry.disable().unwrap();
            assert!(keys.commands().is_empty(), "{left}");
        }

        // The same value with its program there is another copy's: kept.
        let keys = MemoryRunKeys::with_startup_list();
        let other = format!("\"{gone}\" --minimized");
        keys.put_command("Scribe", &other);
        let entry = SignInEntry::new(
            Entry::new("Scribe", NATIVE_EXE, &["--minimized"]),
            keys.clone(),
        )
        .with_program_check(move |path| path == gone);
        entry.disable().unwrap();
        assert_eq!(
            keys.commands(),
            BTreeMap::from([("Scribe".to_string(), other)])
        );
    }

    /// An entry this copy wrote without the flag (as older releases did)
    /// is still this copy's; one the user switched off in Windows'
    /// Startup apps list reads as off and is switched on by enable.
    #[test]
    fn outdated_and_switched_off_entries() {
        let keys = MemoryRunKeys::with_startup_list();
        keys.put_command("Scribe", &format!("{TAURI_EXE} "));
        let entry = native("Scribe", TAURI_EXE, &keys);
        assert!(entry.is_enabled().unwrap());

        keys.put_approved("Scribe", &[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(!entry.is_enabled().unwrap());
        entry.enable().unwrap();
        assert_eq!(keys.approved("Scribe").unwrap(), Some(APPROVED_ON.to_vec()));
        assert!(entry.is_enabled().unwrap());

        entry.disable().unwrap();
        assert!(keys.commands().is_empty());
    }

    /// Each flavor writes and removes only the value with its own name.
    #[test]
    fn a_flavor_never_touches_the_other_flavors_value() {
        let keys = MemoryRunKeys::with_startup_list();
        let stable = format!("\"{TAURI_EXE}\" --minimized");
        keys.put_command("Scribe", &stable);
        let dev = native("Scribe Dev", NATIVE_EXE, &keys);
        dev.enable().unwrap();
        dev.disable().unwrap();
        assert_eq!(
            keys.commands(),
            BTreeMap::from([("Scribe".to_string(), stable)])
        );
    }

    /// A refused entry reads as off and refuses both writes with its reason.
    #[test]
    fn a_refused_entry_reads_off_and_writes_nothing() {
        let entry = SignInEntry::refused("not the installed copy");
        assert!(!entry.is_allowed());
        assert!(!entry.is_enabled().unwrap());
        assert_eq!(
            entry.enable().unwrap_err().to_string(),
            "not the installed copy"
        );
        assert_eq!(
            entry.disable().unwrap_err().to_string(),
            "not the installed copy"
        );
    }

    #[test]
    fn this_app_is_an_absolute_path() {
        let entry = Entry::for_this_app("Scribe", &[]).unwrap();
        assert!(std::path::Path::new(&entry.exe).is_absolute());
    }
}
