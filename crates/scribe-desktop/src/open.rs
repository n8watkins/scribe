//! Opening files, folders and links, replacing `tauri-plugin-opener` 2.7.3
//! (Phase 2 step 5, docs/NATIVE-PHASE2.md).
//!
//! The plugin opened everything through the `open` crate's `that_detached`
//! (`open.rs:9`-`:16`), built with `shellexecute-on-windows`, which is
//! `ShellExecuteExW` "open" on Windows, `open` on macOS and `xdg-open` (or
//! the other openers it finds) on Linux. So does this, with the same crate
//! and the same feature, and Scribe's own callers keep what they had:
//!
//! - [`path`] opens whatever the engine asks for, as the plugin's
//!   `Opener::open_path` did (`lib.rs:128`-`:134`; unlike the free function
//!   `open_path`, it does not look for the path first, and Scribe's callers
//!   called the method);
//! - [`show_file`] is Scribe's own: the plugin's `reveal_item_in_dir` was
//!   never used;
//! - [`link`] replaces `Opener::open_url` (`lib.rs:74`-`:77`) and opens
//!   `https` links only. Every caller (the window's license link, the release
//!   page, the GitHub sign-in page) names an `https` page, so the narrower
//!   rule changes nothing for them and keeps a page from starting a program;
//! - [`windows_settings`] is Scribe's own, for the pages of Windows' Settings
//!   it names.
//!
//! The plugin also installed a click handler in every page that sent
//! `target="_blank"`, `mailto:` and `tel:` links to the system. That is gone
//! with it: an external link in the window must call `openLink`
//! (`app/src/backend.ts`), which the frontend test in
//! `app/src/externalLinks.test.ts` enforces.

use std::path::Path;

/// Opens a file or folder with the program the system has for it.
pub fn path(path: &Path) -> Result<(), String> {
    ::open::that_detached(path).map_err(|error| error.to_string())
}

/// Opens the system's file browser with the file `path` selected (Windows
/// and macOS), or on its folder (Linux, where file browsers have no common
/// way to select). The caller has looked that the file is there: Explorer
/// opens some other folder for one that is not, and says nothing.
pub fn show_file(path: &Path) -> Result<(), String> {
    // Checked everywhere, so a test on any system finds a caller's mistake.
    let argument = select_argument(path)?;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // By its full path, so nothing else named explorer.exe is started.
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        // Its exit code is not looked at: it is 1 when all went well.
        std::process::Command::new(Path::new(&windows).join("explorer.exe"))
            .raw_arg(argument)
            .spawn()
            .map(drop)
            .map_err(|error| error.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = argument;
        let shown = std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .status()
            .map_err(|error| error.to_string())?;
        shown
            .success()
            .then_some(())
            .ok_or_else(|| "Finder could not show it.".to_string())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = argument;
        // One that is absolute and names a file has a folder.
        self::path(path.parent().unwrap_or(path))
    }
}

/// Explorer's argument that selects `path`. Explorer reads its command line
/// itself: the quotes go around the path alone, not around the whole argument
/// as Rust would put them, or it opens Documents instead for a path with a
/// space. A comma is safe only inside the quotes, and a `/` starts a switch.
fn select_argument(path: &Path) -> Result<std::ffi::OsString, String> {
    let text = path
        .to_str()
        .ok_or("Its path has characters that cannot be passed on.")?;
    if !path.is_absolute() {
        return Err("Its path is not a full one.".to_string());
    }
    // No Windows file name can have one, and it would end the argument.
    if text.contains('"') || text.chars().any(char::is_control) {
        return Err("Its path has characters that cannot be passed on.".to_string());
    }
    Ok(format!("/select,\"{}\"", text.replace('/', "\\")).into())
}

/// Opens a web link in the user's browser: `https` only, whoever asks (a
/// window, the engine's sign-in page, the release page). The plugin opened
/// any URL; every link Scribe opens is `https`, and refusing the rest means
/// nothing can use this to start a program or open a file.
pub fn link(link: &str) -> Result<(), String> {
    check_link(link)?;
    ::open::that_detached(link).map_err(|error| error.to_string())
}

/// A page of Windows' own Settings that Scribe sends the user to. A list, not
/// an address, so that nobody can hand over one of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsSettings {
    /// Device encryption, or BitLocker where Windows has that instead.
    DriveEncryption,
}

impl WindowsSettings {
    fn address(self) -> &'static str {
        match self {
            Self::DriveEncryption => "ms-settings:deviceencryption",
        }
    }
}

/// Opens a page of Windows' Settings; refused on every other system.
pub fn windows_settings(page: WindowsSettings) -> Result<(), String> {
    if !cfg!(windows) {
        return Err(format!("There is no {} here.", page.address()));
    }
    ::open::that_detached(page.address()).map_err(|error| error.to_string())
}

/// Why `link` is not one [`link`] opens, in a sentence for the log.
pub fn check_link(link: &str) -> Result<(), String> {
    const SCHEME: &str = "https://";
    let has_scheme = link
        .get(..SCHEME.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(SCHEME));
    if !has_scheme {
        return Err("Scribe opens only https links.".to_string());
    }
    let rest = &link[SCHEME.len()..];
    // A host must follow, and nothing a shell could read as more than one
    // argument or as a line break.
    if rest.is_empty() || rest.starts_with(['/', '?', '#', '\\']) {
        return Err("That link has no address.".to_string());
    }
    if link.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("That link has characters Scribe will not open.".to_string());
    }
    Ok(())
}

/// Where every release page and release notes link must lead: a page of
/// Scribe's own repository on GitHub.
pub const RELEASE_PAGES: &str = "https://github.com/n8watkins/scribe/";
const RELEASE_HOST: &str = "github.com";
const RELEASE_PATH: &str = "/n8watkins/scribe/";

/// The address a release page or release notes link opens, or why it is
/// refused: both shells' "open the release page" command (the Updates
/// card's buttons and every link in the notes) open only a page under
/// [`RELEASE_PAGES`], and open it as this returns it.
///
/// The address is parsed as the browser will parse it (the `url` crate
/// follows the WHATWG URL standard), so a path that leaves the repository
/// with dot segments (`/n8watkins/scribe/../../other/repo`) is resolved
/// before its path is checked, and refused. Anything a browser could read
/// another way is refused outright, before parsing: a percent-encoded dot,
/// slash or backslash (`%2e`, `%2f`, `%5c`), a backslash (which the browser
/// reads as a slash), user information (`user@`) and a port other than
/// https's own. The bare repository address (no slash after `scribe`) is
/// refused, as the check this replaces refused it.
pub fn release_link(link: &str) -> Result<String, String> {
    const REFUSED: &str = "Scribe opens only its own pages on GitHub from here.";
    check_link(link)?;
    let lower = link.to_ascii_lowercase();
    if link.contains('\\') || ["%2e", "%2f", "%5c"].iter().any(|s| lower.contains(s)) {
        return Err(REFUSED.to_string());
    }
    let parsed = url::Url::parse(link).map_err(|_| REFUSED.to_string())?;
    let own = parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.port().is_none()
        && parsed.host_str() == Some(RELEASE_HOST)
        && parsed.path().starts_with(RELEASE_PATH);
    if !own {
        return Err(REFUSED.to_string());
    }
    let normalized = String::from(parsed);
    // What is opened passes the general rule too (the parser may have
    // encoded characters, never added a space or a control character).
    check_link(&normalized)?;
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The quotes are around the path only, and slashes are Windows' own.
    #[test]
    fn explorer_is_asked_to_select_the_file() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        for (rest, argument) in [
            ("clips/a.wav", r"clips\a.wav"),
            (
                "Users/Ann Lee, Jr/a b/tx_1.wav",
                r"Users\Ann Lee, Jr\a b\tx_1.wav",
            ),
            ("Zoë/å & %TEMP% ^.wav", r"Zoë\å & %TEMP% ^.wav"),
        ] {
            let path = Path::new(root).join(rest);
            let start = root.replace('/', r"\");
            assert_eq!(
                select_argument(&path).unwrap().to_str(),
                Some(format!("/select,\"{start}{argument}\"").as_str())
            );
        }
    }

    /// Not called on Windows: it would open there.
    #[cfg(not(windows))]
    #[test]
    fn windows_settings_are_only_on_windows() {
        let refused = windows_settings(WindowsSettings::DriveEncryption).unwrap_err();
        assert!(refused.contains("ms-settings:deviceencryption"));
    }

    /// What cannot be put safely in Explorer's command line is refused before
    /// anything is started.
    #[test]
    fn a_path_that_could_become_another_argument_is_refused() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        for path in [
            "a.wav".to_string(),
            "clips/a.wav".to_string(),
            String::new(),
            format!("{root}a\" /root,x"),
            format!("{root}a\nb.wav"),
        ] {
            assert!(show_file(Path::new(&path)).is_err(), "{path:?}");
        }
    }

    #[test]
    fn release_pages_are_opened_as_written() {
        for link in [
            "https://github.com/n8watkins/scribe/releases",
            "https://github.com/n8watkins/scribe/releases/latest",
            "https://github.com/n8watkins/scribe/releases/tag/beta",
            "https://github.com/n8watkins/scribe/releases/tag/v0.20.0",
            "https://github.com/n8watkins/scribe/blob/main/docs/README.md",
            "https://github.com/n8watkins/scribe/pull/228#issuecomment-1",
            "https://github.com/n8watkins/scribe/issues?q=is%3Aopen",
            "https://github.com/n8watkins/scribe/",
            // Harmless: still a page of the repository on github.com.
            "https://github.com/n8watkins/scribe/@evil.example/",
        ] {
            assert_eq!(release_link(link).as_deref(), Ok(link), "{link}");
        }
    }

    /// A dot segment that stays inside the repository, capitals in the
    /// scheme or host and https's own port written out are resolved as the
    /// browser resolves them, and the resolved address is what opens.
    #[test]
    fn a_link_is_opened_as_the_browser_resolves_it() {
        for (link, opened) in [
            (
                "https://github.com/n8watkins/scribe/releases/../pulls",
                "https://github.com/n8watkins/scribe/pulls",
            ),
            (
                "HTTPS://GitHub.com/n8watkins/scribe/./releases",
                "https://github.com/n8watkins/scribe/releases",
            ),
            (
                "https://github.com:443/n8watkins/scribe/releases",
                "https://github.com/n8watkins/scribe/releases",
            ),
        ] {
            assert_eq!(release_link(link).as_deref(), Ok(opened), "{link}");
        }
    }

    #[test]
    fn anything_outside_the_repository_is_refused() {
        for link in [
            // The review's case: dot segments out of the repository.
            "https://github.com/n8watkins/scribe/../../other/repo",
            "https://github.com/n8watkins/scribe/../scribe-other/x",
            "https://github.com/n8watkins/scribe/releases/../../../other",
            "https://github.com/n8watkins/scribe/./../x",
            // The same, percent-encoded (the browser decodes `%2e` as a dot
            // in a path segment), or with encoded slashes and backslashes.
            "https://github.com/n8watkins/scribe/%2e%2e/%2e%2e/other/repo",
            "https://github.com/n8watkins/scribe/%2E%2E/%2E%2E/other/repo",
            "https://github.com/n8watkins/scribe/.%2e/.%2e/other/repo",
            "https://github.com/n8watkins/scribe/%2e./x",
            "https://github.com/n8watkins/scribe/..%2f..%2fother%2frepo",
            "https://github.com/n8watkins/scribe/..%2F..%2Fother",
            "https://github.com/n8watkins/scribe/..%5c..%5cother",
            // A backslash, which the browser reads as a slash.
            r"https://github.com/n8watkins/scribe/..\..\other\repo",
            r"https://github.com\n8watkins\scribe\releases",
            // User information, which hides the real host or its owner.
            "https://user@github.com/n8watkins/scribe/releases",
            "https://user:pass@github.com/n8watkins/scribe/releases",
            "https://github.com@evil.example/n8watkins/scribe/",
            "https://github.com/n8watkins/scribe@evil.example/n8watkins/scribe/",
            // A port that is not https's own.
            "https://github.com:8443/n8watkins/scribe/releases",
            "https://github.com:80/n8watkins/scribe/releases",
            // Another host, or this one with more to it.
            "https://evil.example/n8watkins/scribe/releases",
            "https://github.com.evil.example/n8watkins/scribe/",
            "https://gist.github.com/n8watkins/scribe/",
            "https://www.github.com/n8watkins/scribe/releases",
            "https://github.com./n8watkins/scribe/releases",
            "https://xn--github-xyz.com/n8watkins/scribe/",
            // Another repository or owner with the same start.
            "https://github.com/n8watkins/scribe-other/releases",
            "https://github.com/n8watkins/scribes/",
            "https://github.com/N8watkins/scribe/releases",
            "https://github.com/other/scribe/releases",
            "https://github.com/n8watkins/",
            // The bare repository address, refused as before.
            "https://github.com/n8watkins/scribe",
            "https://github.com/n8watkins/scribe?tab=readme",
            "https://github.com/n8watkins/scribe#readme",
            // Not https, or not a link at all.
            "http://github.com/n8watkins/scribe/releases",
            "javascript:alert(1)//https://github.com/n8watkins/scribe/",
            "file:///n8watkins/scribe/",
            "https://github.com/n8watkins/scribe/ releases",
            "https://github.com/n8watkins/scribe/\nreleases",
            "https://github.com/n8watkins/scribe/\treleases",
            "",
        ] {
            assert!(release_link(link).is_err(), "{link:?} was accepted");
        }
    }

    #[test]
    fn https_links_are_opened() {
        for link in [
            "https://github.com/n8watkins/scribe/releases",
            "https://HUGGINGFACE.co/x?a=1#b",
            "HTTPS://example.com",
            "https://example.com:8443/path",
            "https://creativecommons.org/licenses/by/4.0/",
        ] {
            assert_eq!(check_link(link), Ok(()), "{link}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for link in [
            "http://example.com",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "data:text/html,hi",
            "ftp://example.com",
            "mailto:a@b.c",
            "calc.exe",
            r"C:\Windows\System32\calc.exe",
            "/etc/passwd",
            "./relative/page.html",
            "//example.com",
            "example.com",
            "",
            "https:",
            "https:/example.com",
            // A scheme only, or a path where the host belongs.
            "https://",
            "https:///etc/passwd",
            "https://?x",
            "https://#x",
            r"https://\\server\share",
            // Whitespace and control characters.
            " https://example.com",
            "https://example.com\nstart calc",
            "https://exa mple.com",
            "https://example.com\0",
            "https://example.com\t",
            // Not a scheme of its own, only text that contains one.
            "xhttps://example.com",
            "view-source:https://example.com",
        ] {
            assert!(check_link(link).is_err(), "{link:?} was accepted");
        }
    }

    /// A refused link never reaches the system, and says so.
    #[test]
    fn a_refused_link_is_an_error_not_an_open() {
        assert_eq!(
            link("file:///etc/passwd"),
            Err("Scribe opens only https links.".to_string())
        );
    }

    /// A multi-byte character right at the length of the scheme must not
    /// panic the check.
    #[test]
    fn the_check_is_safe_on_any_text() {
        for link in [
            "https:/é",
            "ééééééé",
            "https://é",
            "\u{1F600}\u{1F600}\u{1F600}",
        ] {
            let _ = check_link(link);
        }
    }
}
