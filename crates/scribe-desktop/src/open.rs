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
//! - [`link`] replaces `Opener::open_url` (`lib.rs:74`-`:77`) and opens
//!   `https` links only. Every caller (the window's license link, the release
//!   page, the GitHub sign-in page) names an `https` page, so the narrower
//!   rule changes nothing for them and keeps a page from starting a program.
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

/// Opens a web link in the user's browser: `https` only, whoever asks (a
/// window, the engine's sign-in page, the release page). The plugin opened
/// any URL; every link Scribe opens is `https`, and refusing the rest means
/// nothing can use this to start a program or open a file.
pub fn link(link: &str) -> Result<(), String> {
    check_link(link)?;
    ::open::that_detached(link).map_err(|error| error.to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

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
