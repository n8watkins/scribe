//! What the About page shows, decided as today's window decides it, with no
//! toolkit in it: the open tab (`AboutView`, `app/src/views/About.tsx`), the
//! releases of the bundled changelog (`releaseHistory` in
//! `app/src/lib/releaseNotes.ts`, `ReleaseHistory` in `ReleaseNotes.tsx`)
//! and Copy diagnostics' three states and its error line
//! (`CopyDiagnostics.tsx`).

use std::time::Duration;

use scribe_core::error::CommandError;

/// Where "Releases on GitHub" goes (`RELEASES_URL` in `ReleaseNotes.tsx`).
pub const RELEASES_URL: &str = crate::update_view::RELEASES_URL;

/// Where the Slint attribution goes (`AboutSlint`'s link). Only the native
/// page has it: Slint's license asks for it in an About screen.
pub const SLINT_URL: &str = "https://slint.dev";

/// How long the button says "Copied" (today's 2500 ms timer).
pub const COPIED_FOR: Duration = Duration::from_millis(2500);

/// The page's tabs, in today's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Details,
    Releases,
    Features,
    Setup,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Details, Tab::Releases, Tab::Features, Tab::Setup];

    /// Today's tab id (`about-tab-<id>`), which a proof run asks for a tab
    /// by (`about-tab <id>`). The tabs' names are the page's
    /// (`ui/pages/about.slint`), in this order.
    pub fn id(self) -> &'static str {
        match self {
            Tab::Details => "app-details",
            Tab::Releases => "release-notes",
            Tab::Features => "features",
            Tab::Setup => "setup",
        }
    }

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or_default()
    }

    pub fn from_index(index: usize) -> Option<Tab> {
        Tab::ALL.get(index).copied()
    }

    /// The tab by its id.
    pub fn from_name(name: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.id() == name)
    }
}

/// One release of the changelog (`ReleaseEntry`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// `YYYY-MM-DD`, when the heading gives one.
    pub date: Option<String>,
    pub notes: String,
}

/// `^##\s+v?(\d+\.\d+\.\d+[^\s]*)(?:\s+\S\s+(\d{4}-\d{2}-\d{2}))?`: the
/// version and date of a release's heading.
fn release_heading(line: &str) -> Option<(String, Option<String>)> {
    let rest = line.strip_prefix("##")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('v').unwrap_or(rest);
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let version = &rest[..end];
    // `\d+\.\d+\.\d+` and then anything but a blank.
    let mut parts = version.splitn(3, '.');
    let numbers = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (Some(major), Some(minor), Some(patch)) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let patch_digits = patch.bytes().take_while(u8::is_ascii_digit).count();
    if !numbers(major) || !numbers(minor) || patch_digits == 0 {
        return None;
    }
    // `\s+\S\s+(\d{4}-\d{2}-\d{2})`: one mark between blanks, then the date.
    let date = (|| {
        let after = &rest[end..];
        let trimmed = after.trim_start();
        if trimmed.len() == after.len() {
            return None;
        }
        let mut chars = trimmed.chars();
        chars.next().filter(|c| !c.is_whitespace())?;
        let tail = chars.as_str();
        let date = tail.trim_start();
        if date.len() == tail.len() {
            return None;
        }
        let date = date.get(..10)?;
        let b = date.as_bytes();
        let shape = b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        });
        shape.then(|| date.to_string())
    })();
    Some((version.to_string(), date))
}

/// Every `## <version> - <date>` section of a Keep-a-Changelog style file,
/// newest first (the file's own order); sections with no notes are left out
/// (`releaseHistory`).
pub fn release_history(markdown: &str) -> Vec<Release> {
    let mut entries = Vec::new();
    let mut current: Option<(String, Option<String>, Vec<&str>)> = None;
    let mut flush = |current: Option<(String, Option<String>, Vec<&str>)>| {
        if let Some((version, date, body)) = current {
            let notes = body.join("\n").trim().to_string();
            if !notes.is_empty() {
                entries.push(Release {
                    version,
                    date,
                    notes,
                });
            }
        }
    };
    for line in markdown.lines() {
        if let Some((version, date)) = release_heading(line) {
            flush(current.take());
            current = Some((version, date, Vec::new()));
        } else if line
            .strip_prefix("##")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        {
            flush(current.take());
        } else if let Some((_, _, body)) = current.as_mut() {
            body.push(line);
        }
    }
    flush(current);
    entries
}

/// "2026-11-09" to "Nov 9, 2026" (`formatReleaseDate`, `dateStyle:
/// "medium"`), always in the en-US form; a date that is not one stays as
/// it is.
pub fn release_date(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parsed = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d");
    match parsed {
        Ok(day) => {
            use chrono::Datelike;
            format!(
                "{} {}, {}",
                MONTHS[day.month0() as usize],
                day.day(),
                day.year()
            )
        }
        Err(_) => date.to_string(),
    }
}

/// Copy diagnostics' button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyState {
    #[default]
    Idle,
    /// Off, "Copying...".
    Copying,
    /// "Copied" with a check, for [`COPIED_FOR`].
    Copied,
}

/// The report as it goes on the clipboard: today's adds the web view's
/// user agent after it (`WebView: …`); the native shell says what it is
/// instead.
pub fn diagnostics_text(report: &str) -> String {
    format!("{}\nWindow: native (Slint)\n", report.trim_end())
}

/// Today's `commandErrorMessage`: the friendly text of a mapped code, else
/// the message, else the code (`crate::friendly_error`).
pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AboutModel {
    pub tab: Tab,
    /// The running version, once read ("..." until then, as today's).
    pub version: Option<String>,
    pub releases: Vec<Release>,
    /// Counts each new list of releases, so the window rebuilds the list
    /// only when it changed.
    pub releases_round: u64,
    /// Whether the changelog was asked for ([`AboutModel::ask_notes`]).
    pub notes_asked: bool,
    pub copy: CopyState,
    /// Which copy the state belongs to: a "Copied" of an earlier copy does
    /// not end a later one's.
    pub copy_round: u64,
    /// Why the last copy failed (today's `error`, under the button); it
    /// goes when the next copy starts.
    pub error: Option<String>,
}

impl AboutModel {
    /// The version shown after "v".
    pub fn version_text(&self) -> &str {
        self.version.as_deref().unwrap_or("...")
    }

    /// Whether `release` is the running version (its "Installed" badge).
    pub fn installed(&self, release: &Release) -> bool {
        self.version.as_deref() == Some(release.version.as_str())
    }

    /// The version and the changelog arrived.
    pub fn loaded(&mut self, version: String, changelog: &str) {
        self.version = Some(version);
        self.notes_loaded(changelog);
    }

    /// The running version arrived. Releases already listed are drawn
    /// again, for their "Installed" badge.
    pub fn version_read(&mut self, version: String) {
        self.version = Some(version);
        if !self.releases.is_empty() {
            self.releases_round += 1;
        }
    }

    /// The changelog arrived: its releases, newest first.
    pub fn notes_loaded(&mut self, changelog: &str) {
        self.releases = release_history(changelog);
        self.releases_round += 1;
    }

    /// Whether the changelog is to be read now: the first time Release
    /// notes is the tab. The other tabs never show the releases, so the
    /// page reads and parses the changelog only for this one.
    pub fn ask_notes(&mut self) -> bool {
        if self.tab != Tab::Releases || self.notes_asked {
            return false;
        }
        self.notes_asked = true;
        true
    }

    /// Copy diagnostics was pressed: the copy's round, or `None` while one
    /// runs (the button is off then).
    pub fn begin_copy(&mut self) -> Option<u64> {
        if self.copy == CopyState::Copying {
            return None;
        }
        self.copy = CopyState::Copying;
        self.copy_round += 1;
        self.error = None;
        Some(self.copy_round)
    }

    /// The copy's answer: "Copied", or back to the button with the reason.
    pub fn copied(&mut self, round: u64, answer: Result<(), CommandError>) {
        if round != self.copy_round {
            return;
        }
        match answer {
            Ok(()) => self.copy = CopyState::Copied,
            Err(error) => {
                self.copy = CopyState::Idle;
                self.error = Some(error_text(&error));
            }
        }
    }

    /// [`COPIED_FOR`] after a copy: the button says "Copy diagnostics"
    /// again, unless another copy started since.
    pub fn copied_shown(&mut self, round: u64) {
        if round == self.copy_round && self.copy == CopyState::Copied {
            self.copy = CopyState::Idle;
        }
    }
}
