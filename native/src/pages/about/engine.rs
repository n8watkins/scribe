//! What the About page asks of the engine: the running version (today's
//! `getVersion`), the changelog bundled with the app (`releaseNotes.ts`
//! imports `CHANGELOG.md`), the diagnostics report and the clipboard
//! (`collect_diagnostics` and `navigator.clipboard.writeText` in
//! `CopyDiagnostics.tsx`), and a link opened in the browser
//! (`open_release_page`). [`CoreAbout`] is the real engine, each call the
//! body of what it stands for; a proof run gets the fixture engine
//! (`fixtures::FixtureAbout`) and the tests their own.

use scribe_core::{core::Core, error::CommandError};

/// The changelog bundled with this build, as the web view bundles it, so
/// the release notes show offline.
pub const BUNDLED_CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

/// The engine's answers behind the page. Every call blocks; the page runs
/// them on a thread of its own (`AboutController`).
pub trait AboutEngine: Send + Sync + 'static {
    /// The running version (`Host::app_version`: the app's, or a Dev
    /// build's own).
    fn version(&self) -> String;
    /// The changelog the release notes are read from.
    fn changelog(&self) -> String;
    /// `collect_diagnostics`: the plain-text report.
    fn diagnostics(&self) -> Result<String, CommandError>;
    /// An ordinary clipboard write (`navigator.clipboard.writeText`), which
    /// Clipboard History may keep.
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
    /// `open_release_page`: one of Scribe's pages on GitHub, in the browser;
    /// or Slint's site, from the attribution only the native page has.
    fn open_url(&self, url: &str) -> Result<(), CommandError>;
}

/// The real engine's answers.
pub struct CoreAbout(pub Core);

impl AboutEngine for CoreAbout {
    fn version(&self) -> String {
        self.0.host().app_version()
    }

    fn changelog(&self) -> String {
        BUNDLED_CHANGELOG.to_string()
    }

    fn diagnostics(&self) -> Result<String, CommandError> {
        scribe_core::diagnostics::collect(&self.0)
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        let failed = |error: arboard::Error| {
            CommandError::new(
                "clipboard_write_failed",
                format!("Could not write the clipboard. {error}"),
            )
        };
        arboard::Clipboard::new()
            .map_err(failed)?
            .set_text(text.to_string())
            .map_err(failed)
    }

    fn open_url(&self, url: &str) -> Result<(), CommandError> {
        // Today's `open_release_page` opens Scribe's own pages only, by the
        // rule the update screens use; the native page also opens Slint's
        // site, exactly that address, from its attribution.
        let url = if url == super::model::SLINT_URL {
            url.to_string()
        } else {
            scribe_desktop::open::release_link(url).map_err(|_| {
                CommandError::new("invalid_url", "Refusing to open a non-release URL.")
            })?
        };
        self.0
            .host()
            .open_url(&url)
            .map_err(|error| CommandError::new("open_url_failed", error))
    }
}
