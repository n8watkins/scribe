//! Scribe for macOS and Linux is paused (the owner's decision, 2026-12-13):
//! Scribe goes on as a Windows app, and this Tauri app on macOS and Linux
//! keeps working as it is, with no updates for now. The code stays, so the
//! two systems can come back.
//!
//! On a paused system this app
//! - shows a notice once, inside its own window, that says so (the window
//!   asks [`notice_pending`] through `platform_paused_notice_pending`, and
//!   closing the notice records the version it was closed in);
//! - never checks the update feed: the stable feed is Windows' alone, and
//!   once Windows moves to the native app it names versions that have no
//!   macOS or Linux package, which a check here would announce as an update
//!   the user cannot install.
//!
//! Windows is never paused, so nothing here changes it.
//!
//! The decision takes the system as an argument, so the tests prove the
//! macOS and Linux answers on any machine; [`Os::current`] is the one place
//! that reads the build target.

/// The system this copy was built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }
}

/// The error code `update_check` answers with on a paused system.
pub const CHECKS_PAUSED: &str = "update_checks_paused";

/// What `update_check` says on a paused system.
pub const CHECKS_PAUSED_MESSAGE: &str =
    "Scribe for macOS and Linux is paused, so it no longer checks for updates.";

/// Whether Scribe on `os` is paused: macOS and Linux, never Windows.
pub fn paused(os: Os) -> bool {
    os != Os::Windows
}

/// Whether this copy checks the update feed: only where it is not paused.
pub fn checks_for_updates(os: Os) -> bool {
    !paused(os)
}

/// Whether the paused notice shows now: on a paused system, until it has
/// been closed once. `seen` is the version it was closed in, if any.
pub fn notice_pending(os: Os, seen: Option<&str>) -> bool {
    paused(os) && seen.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_and_linux_are_paused_and_windows_is_not() {
        assert!(paused(Os::Macos));
        assert!(paused(Os::Linux));
        assert!(!paused(Os::Windows));
    }

    #[test]
    fn only_windows_checks_for_updates() {
        assert!(checks_for_updates(Os::Windows));
        assert!(!checks_for_updates(Os::Macos));
        assert!(!checks_for_updates(Os::Linux));
    }

    #[test]
    fn the_notice_shows_on_macos_and_linux_until_it_is_closed() {
        for os in [Os::Macos, Os::Linux] {
            assert!(notice_pending(os, None), "{os:?} never showed the notice");
            assert!(!notice_pending(os, Some("0.20.0")), "{os:?} shows it again");
        }
    }

    #[test]
    fn windows_never_shows_the_notice() {
        assert!(!notice_pending(Os::Windows, None));
        assert!(!notice_pending(Os::Windows, Some("0.20.0")));
    }

    #[test]
    fn this_build_knows_its_system() {
        let expected = if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        };
        assert_eq!(Os::current(), expected);
        // The Windows build, the one users get from here on, is never paused.
        assert_eq!(paused(Os::current()), !cfg!(windows));
    }

    /// The launch check and the six-hourly poll start only where updates
    /// are checked, and the window's own check is refused on a paused
    /// system, so a macOS or Linux copy never reads the feed.
    #[test]
    fn a_paused_copy_never_reads_the_feed() {
        let lib = include_str!("lib.rs");
        let spawn = lib.find("updates::spawn(&core)").unwrap();
        let guard = lib[..spawn]
            .rfind("platform_pause::checks_for_updates(platform_pause::Os::current())")
            .expect("updates::spawn is not guarded by checks_for_updates");
        assert!(
            spawn - guard < 400,
            "the guard is not right before updates::spawn"
        );

        let shell = include_str!("commands/shell.rs");
        let check = &shell[shell.find("pub async fn update_check(").unwrap()..];
        // The function's closing brace; "\n}" matches CRLF checkouts too.
        let check = &check[..check.find("\n}").unwrap()];
        let refusal = check
            .find("platform_pause::CHECKS_PAUSED")
            .expect("update_check does not refuse on a paused system");
        assert!(
            refusal < check.find("check_now").unwrap(),
            "update_check reads the feed before it refuses"
        );
    }
}
