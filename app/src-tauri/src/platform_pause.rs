//! Scribe for macOS and Linux is paused (the owner's decision, 2026-12-13):
//! Scribe goes on as a Windows app, and this Tauri app on macOS and Linux
//! keeps working as it is, with no updates for now. The code stays, so the
//! two systems can come back.
//!
//! On a paused system this app shows a notice that says so, inside its own
//! window, once ever: the window asks [`notice_pending`] through
//! `platform_paused_notice_pending`, and closing the notice stores the
//! version it was closed in. That version is only a record (it shows in
//! the database for support); any stored value means "closed", so a later
//! version never shows the notice again. A future paused build that must
//! show a new notice needs a new database key, not this one.
//!
//! Update checks go on as before. The engine offers a macOS or Linux copy a
//! newer version only when the feed lists a release for its system
//! (`scribe_core::updates::UpdateOs`), which it does not while the pause
//! lasts; if the two systems come back, their copies hear of it.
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

/// Whether Scribe on `os` is paused: macOS and Linux, never Windows.
pub fn paused(os: Os) -> bool {
    os != Os::Windows
}

/// Whether the paused notice shows now: on a paused system, until it has
/// been closed once (`closed_before`), in any version.
pub fn notice_pending(os: Os, closed_before: bool) -> bool {
    paused(os) && !closed_before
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
    fn the_notice_shows_on_macos_and_linux_until_it_is_closed_once() {
        for os in [Os::Macos, Os::Linux] {
            assert!(notice_pending(os, false), "{os:?} never showed the notice");
            assert!(!notice_pending(os, true), "{os:?} shows it again");
        }
    }

    #[test]
    fn windows_never_shows_the_notice() {
        assert!(!notice_pending(Os::Windows, false));
        assert!(!notice_pending(Os::Windows, true));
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
}
