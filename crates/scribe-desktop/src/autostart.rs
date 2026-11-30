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

use std::{io, path::PathBuf};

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

// The text of each system's entry. Plain functions on every system, so the
// byte-for-byte tests run everywhere; each is used by its own system.

/// The Windows `Run` value: the quoted program and its arguments.
#[allow(dead_code)]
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
mod imp {
    use super::{windows_command, Entry};
    use std::io;
    use windows_registry::{Key, CURRENT_USER, LOCAL_MACHINE};

    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// The 12 bytes Windows' Startup apps list stores for "on".
    const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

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
        CURRENT_USER
            .create(places.run)
            .and_then(|key| key.set_string(&entry.name, windows_command(entry)))
            .map_err(io_error)?;
        // Windows' own switch: set "on" only when its key exists, as before.
        match CURRENT_USER.options().write().open(places.approved) {
            Ok(key) => key
                .set_bytes(&entry.name, windows_registry::Type::Bytes, &APPROVED_ON)
                .map_err(io_error),
            Err(error) if is_not_found(&error) => Ok(()),
            Err(error) => Err(io_error(error)),
        }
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

    #[test]
    fn this_app_is_an_absolute_path() {
        let entry = Entry::for_this_app("Scribe", &[]).unwrap();
        assert!(std::path::Path::new(&entry.exe).is_absolute());
    }
}
