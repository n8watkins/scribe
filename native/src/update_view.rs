//! The update screens' side of the shell (Phase 3, Stage 5,
//! `docs/NATIVE-PHASE3.md`): what the engine says about updates, turned into
//! what the screens in `ui/update/` show, and what the user does on them,
//! turned into the engine's commands.
//!
//! The engine already decides everything about updates and publishes its
//! state (`CoreEvent::UpdateState`, `updates::UpdateSnapshot`); this module
//! only reads it, the way `app/src/lib/updates.ts`, `UpdatesPanel.tsx`,
//! `UpdateOverlay.tsx` and `ReleaseNotes.tsx` read it in the web view, and
//! keeps their wording. It has three layers:
//!
//! * [`UpdateModel`], plain state and the rules (which status line, which
//!   button, which phase of the full-window screen), with no toolkit and no
//!   engine, tested on every system;
//! * [`UpdateScreens`], the model with an [`UpdateEngine`] behind it (the
//!   engine's commands, faked in tests) and the user's actions, which run
//!   off the interface thread and tell the screens when something changed;
//! * [`show_in_frame`], which hands the main window's update slots their
//!   state (`window.rs` forwards their callbacks), and [`bind`], the same
//!   for the window that shows the screens on their own.
//!
//! The real engine is [`CoreUpdates`]; the proofs drive the main window
//! with [`fixtures::FixtureEngine`] instead (`--frame-proof`), which needs
//! no network.
//!
//! Nothing here starts a check or an install by itself, and nothing takes
//! the foreground: the screens are drawn into the window the frame gives
//! them (`Stage 3`), and the overlay never raises it.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use scribe_core::core::Core;
use scribe_core::error::CommandError;
use scribe_core::events::CoreEvent;
use scribe_core::updates::{self, ManualReason, UpdateActivity, UpdateCheckResult, UpdateSnapshot};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{FrameSlots, NoteLinks, ScribeWindow};
use crate::update_ui::{
    BannerState, NoteKind, NoteLine, NoteRun, NoteRunKind, NoteWord, OverlayPhase, OverlayState,
    PanelState, UpdateAction, UpdateProofWindow,
};

/// The bundled CHANGELOG, as the web view bundles it (`releaseNotes.ts`), so
/// the notes of the running version show offline.
const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

/// Where "View releases" goes.
pub const RELEASES_URL: &str = "https://github.com/n8watkins/scribe/releases";

// ---- release notes ------------------------------------------------------------

/// One block of release notes, ready to show: a heading, a paragraph, or one
/// bullet of a list (`parseNotes`), each with its line's text as written:
/// its inline marks are read by [`parse_inline`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Heading(String),
    Paragraph(String),
    Bullet(String),
}

/// Splits release notes into headings, paragraphs and bullets
/// (`parseNotes`). Indented lines continue the bullet above them; anything
/// else is plain text, so nothing in the notes is ever treated as HTML. The
/// inline pieces (`**bold**`, `` `code` ``, `[link](https://...)`) stay in
/// the text, for [`parse_inline`].
pub fn parse_notes(markdown: &str) -> Vec<Note> {
    let mut blocks: Vec<Note> = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut list: Option<Vec<String>> = None;

    fn flush_paragraph(blocks: &mut Vec<Note>, paragraph: &mut Vec<String>) {
        if !paragraph.is_empty() {
            blocks.push(Note::Paragraph(paragraph.join(" ")));
            paragraph.clear();
        }
    }
    fn flush_list(blocks: &mut Vec<Note>, list: &mut Option<Vec<String>>) {
        if let Some(items) = list.take() {
            blocks.extend(items.into_iter().map(Note::Bullet));
        }
    }

    for raw in markdown.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_paragraph(&mut blocks, &mut paragraph);
            flush_list(&mut blocks, &mut list);
            continue;
        }
        let bullet = trimmed
            .strip_prefix(['-', '*'])
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map(|rest| rest.trim_start().to_string());
        if let Some(heading) = heading_text(trimmed) {
            flush_paragraph(&mut blocks, &mut paragraph);
            flush_list(&mut blocks, &mut list);
            blocks.push(Note::Heading(heading));
        } else if let Some(item) = bullet.filter(|_| !starts_with_two_blanks(line)) {
            flush_paragraph(&mut blocks, &mut paragraph);
            list.get_or_insert_with(Vec::new).push(item);
        } else if let Some(last) = list
            .as_mut()
            .filter(|items| !items.is_empty() && line.starts_with(char::is_whitespace))
            .and_then(|items| items.last_mut())
        {
            last.push(' ');
            last.push_str(trimmed);
        } else {
            flush_list(&mut blocks, &mut list);
            paragraph.push(trimmed.to_string());
        }
    }
    flush_paragraph(&mut blocks, &mut paragraph);
    flush_list(&mut blocks, &mut list);
    blocks
}

fn starts_with_two_blanks(line: &str) -> bool {
    let mut chars = line.chars();
    matches!((chars.next(), chars.next()), (Some(a), Some(b)) if a.is_whitespace() && b.is_whitespace())
}

/// `#{1,6}\s+(.*)` or a line that is one `**bold**` and nothing else.
fn heading_text(trimmed: &str) -> Option<String> {
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if rest.starts_with(char::is_whitespace) {
            return Some(rest.trim().to_string());
        }
    }
    let inner = trimmed.strip_prefix("**")?.strip_suffix("**")?;
    (!inner.is_empty() && !inner.contains('*')).then(|| inner.trim().to_string())
}

/// What an inline piece of a line is (`NotesInline`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineKind {
    Text,
    Strong,
    Code,
    Link,
}

/// One inline piece of a line: plain text, `**bold**`, `` `code` `` or
/// `[a link](https://...)` with its address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inline {
    pub kind: InlineKind,
    pub text: String,
    /// The link's address; empty for the other kinds.
    pub url: String,
}

impl Inline {
    fn new(kind: InlineKind, text: &str) -> Self {
        Self {
            kind,
            text: text.to_string(),
            url: String::new(),
        }
    }
}

/// Splits one line into text, **bold**, `code` and [links](https://...), as
/// `parseInline` does with its pattern
/// `` \*\*([^*]+)\*\*|`([^`]+)`|\[([^\]]+)\]\((https:\/\/[^)\s]+)\) ``: the
/// first match from the left wins, marks do not nest, and anything that does
/// not match (an unclosed mark, a link that is not https) stays as written.
pub fn parse_inline(text: &str) -> Vec<Inline> {
    let mut pieces = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    while at < text.len() {
        if let Some((piece, len)) = inline_at(&text[at..]) {
            if at > plain {
                pieces.push(Inline::new(InlineKind::Text, &text[plain..at]));
            }
            pieces.push(piece);
            at += len;
            plain = at;
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if plain < text.len() {
        pieces.push(Inline::new(InlineKind::Text, &text[plain..]));
    }
    pieces
}

/// The inline piece `text` starts with and how many bytes it takes, or
/// `None` when no mark starts there.
fn inline_at(text: &str) -> Option<(Inline, usize)> {
    if let Some(body) = text.strip_prefix("**") {
        // `\*\*([^*]+)\*\*`
        let end = body.find('*')?;
        return (end > 0 && body[end..].starts_with("**"))
            .then(|| (Inline::new(InlineKind::Strong, &body[..end]), end + 4));
    }
    if let Some(body) = text.strip_prefix('`') {
        // `` `([^`]+)` ``
        let end = body.find('`')?;
        return (end > 0).then(|| (Inline::new(InlineKind::Code, &body[..end]), end + 2));
    }
    if let Some(body) = text.strip_prefix('[') {
        // `\[([^\]]+)\]\((https:\/\/[^)\s]+)\)`
        let close = body.find(']')?;
        let label = &body[..close];
        let rest = body[close + 1..].strip_prefix("(https://")?;
        let end = rest
            .find(|c: char| c == ')' || c.is_whitespace())
            .unwrap_or(rest.len());
        if label.is_empty() || end == 0 || !rest[end..].starts_with(')') {
            return None;
        }
        let url = format!("https://{}", &rest[..end]);
        // `[` + label + `](` + `https://` + address + `)`
        let len = 1 + close + 2 + "https://".len() + end + 1;
        return Some((
            Inline {
                kind: InlineKind::Link,
                text: label.to_string(),
                url,
            },
            len,
        ));
    }
    None
}

/// The text of one line with its inline pieces reduced to their words, white
/// space collapsed as the browser shows it: what a screen reader reads.
pub fn strip_inline(text: &str) -> String {
    let joined: String = parse_inline(text).into_iter().map(|p| p.text).collect();
    collapse(&joined)
}

/// Runs of white space as one space, none at either end (`white-space:
/// normal`). White space is CSS's: the space, the tab and the line breaks
/// ([`collapsible`]); a no-break space and the other Unicode spaces stay as
/// written, as in the browser.
fn collapse(text: &str) -> String {
    text.split(collapsible)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The white space `white-space: normal` collapses (CSS Text: the space,
/// the tab, the line feed, the carriage return and the form feed). Every
/// other space is a character of the text: a no-break space (U+00A0), a
/// narrow one (U+202F) and a figure space (U+2007) keep the words around
/// them together, as the line breaking rules say ("10\u{a0}MB" never
/// breaks), where `char::is_whitespace` would have made them break points.
fn collapsible(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// A part of an inline piece inside one [`Word`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub kind: InlineKind,
    /// The run's text; a link's whole text.
    pub text: String,
    /// A space follows the text, in the run's own style (inside a code
    /// chip, it is the chip's).
    pub space: bool,
    pub url: String,
    /// The piece starts in this run (a code chip's left edge).
    pub opens: bool,
    /// The piece ends in this run (a code chip's right edge).
    pub closes: bool,
}

/// What lies between two places a line may break, as the browser breaks
/// lines (Unicode line breaking: after a space, after a hyphen before a
/// letter, around a link's button), with the space that follows it. A word
/// never breaks inside unless it is wider than a whole line (`overflow-wrap:
/// anywhere`), which the screens decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub runs: Vec<Run>,
}

impl Word {
    /// The word's text, its runs joined, without the space after it.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (i, run) in self.runs.iter().enumerate() {
            text.push_str(&run.text);
            if run.space && i + 1 < self.runs.len() {
                text.push(' ');
            }
        }
        text
    }

    /// The word's runs cut into one run per user-perceived character, each
    /// in its run's style, for a word wider than a whole line: the screens
    /// lay these out like words and wrap them anywhere (`overflow-wrap:
    /// anywhere`), so a long `code` piece keeps its chip and a long bold
    /// piece its weight. A code piece keeps one left edge (on its first
    /// character) and one right edge (on its last), and the space after a
    /// run inside the word stays on its last character; the space after
    /// the whole word hangs at the end of its line, as in the browser, so
    /// no character carries it (it would take room, and could wrap the
    /// last character alone).
    pub fn characters(&self) -> Vec<Run> {
        use unicode_segmentation::UnicodeSegmentation as _;
        let mut out = Vec::new();
        let last_run = self.runs.len().saturating_sub(1);
        for (r, run) in self.runs.iter().enumerate() {
            let hangs = r == last_run;
            let pieces: Vec<&str> = run.text.graphemes(true).collect();
            if pieces.is_empty() || run.kind == InlineKind::Link {
                out.push(Run {
                    space: run.space && !hangs,
                    ..run.clone()
                });
                continue;
            }
            let last = pieces.len() - 1;
            for (i, piece) in pieces.into_iter().enumerate() {
                out.push(Run {
                    kind: run.kind,
                    text: piece.to_string(),
                    space: run.space && i == last && !hangs,
                    url: run.url.clone(),
                    opens: run.opens && i == 0,
                    closes: run.closes && i == last,
                });
            }
        }
        out
    }
}

/// The object replacement character, which stands for a link's button (an
/// atomic inline) in the text the breaks are found in, as Chromium does.
const OBJECT: char = '\u{FFFC}';

/// A line's inline pieces as words, white space collapsed. `uppercase`
/// capitalizes them (a heading's `text-transform`).
pub fn words(pieces: &[Inline], uppercase: bool) -> Vec<Word> {
    let case = |s: &str| {
        if uppercase {
            s.to_uppercase()
        } else {
            s.to_string()
        }
    };
    // The line's characters, each with the piece it belongs to, spaces
    // collapsed across pieces; a link is one character.
    let mut chars: Vec<(char, usize)> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        if piece.kind == InlineKind::Link {
            chars.push((OBJECT, index));
            continue;
        }
        for c in case(&piece.text).chars() {
            if collapsible(c) {
                if chars.last().is_some_and(|(last, _)| *last != ' ') {
                    chars.push((' ', index));
                }
            } else {
                chars.push((c, index));
            }
        }
    }
    while chars.last().is_some_and(|(c, _)| *c == ' ') {
        chars.pop();
    }
    let flat: String = chars.iter().map(|(c, _)| *c).collect();
    // Where the breaks may go, as character positions.
    let mut breaks: Vec<usize> = Vec::new();
    let mut byte = 0;
    let mut position = 0;
    for (at, _) in unicode_linebreak::linebreaks(&flat) {
        while byte < at {
            byte += flat[byte..].chars().next().map_or(1, char::len_utf8);
            position += 1;
        }
        if position > 0 && position < chars.len() {
            breaks.push(position);
        }
    }
    breaks.push(chars.len());
    // Each piece's first and last character, for the code chip's edges.
    let first = |index: usize| chars.iter().position(|(_, i)| *i == index);
    let last = |index: usize| chars.iter().rposition(|(_, i)| *i == index);
    let mut out = Vec::new();
    let mut start = 0;
    for end in breaks {
        if end <= start {
            continue;
        }
        let mut runs: Vec<Run> = Vec::new();
        let mut at = start;
        while at < end {
            let index = chars[at].1;
            let mut stop = at;
            while stop < end && chars[stop].1 == index {
                stop += 1;
            }
            let piece = &pieces[index];
            let text = if piece.kind == InlineKind::Link {
                // The button's own text, then the space after it, which
                // belongs to the text that follows (never underlined).
                runs.push(Run {
                    kind: InlineKind::Link,
                    text: case(&collapse(&piece.text)),
                    space: false,
                    url: piece.url.clone(),
                    opens: true,
                    closes: true,
                });
                at += 1;
                continue;
            } else {
                chars[at..stop].iter().map(|(c, _)| *c).collect::<String>()
            };
            let space = text.ends_with(' ');
            runs.push(Run {
                kind: piece.kind,
                text: text.trim_end_matches(' ').to_string(),
                space,
                url: String::new(),
                opens: first(index) == Some(at),
                closes: last(index) == Some(stop - 1),
            });
            at = stop;
        }
        out.push(Word { runs });
        start = end;
    }
    out
}

/// "0.10.2" to "0.10"; "0.9.1-42" to "0.9" (`shortVersion`).
pub fn short_version(version: &str) -> String {
    let mut parts = version.split(['.', '-']);
    match (parts.next(), parts.next()) {
        (Some(major), Some(minor)) => format!("{major}.{minor}"),
        _ => version.to_string(),
    }
}

/// The body of `## <version>` in a Keep-a-Changelog style file, without its
/// heading, or `None` when the file has no section for that version
/// (`notesForVersion`).
pub fn notes_for_version(markdown: &str, version: &str) -> Option<String> {
    let lines: Vec<&str> = markdown.lines().collect();
    let is_heading = |line: &str| {
        let Some(rest) = line.strip_prefix("##") else {
            return false;
        };
        let Some(rest) = rest.strip_prefix(char::is_whitespace) else {
            return false;
        };
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('v').unwrap_or(rest);
        rest.strip_prefix(version)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
    };
    let start = lines.iter().position(|line| is_heading(line))?;
    let rest = &lines[start + 1..];
    let end = rest
        .iter()
        .position(|line| {
            line.strip_prefix("##")
                .is_some_and(|tail| tail.starts_with(char::is_whitespace))
        })
        .unwrap_or(rest.len());
    let body = rest[..end].join("\n");
    let body = body.trim();
    (!body.is_empty()).then(|| body.to_string())
}

/// The bundled notes for `version`, or `None` (`bundledNotes`).
pub fn bundled_notes(version: &str) -> Option<String> {
    notes_for_version(CHANGELOG, version)
}

/// A beta version (`0.18.0-rc.1`), as the engine tells one apart
/// (`isBetaVersion`).
pub fn is_beta_version(version: &str) -> bool {
    let v = version.strip_prefix('v').unwrap_or(version);
    let Some((core, rc)) = v.split_once("-rc.") else {
        return false;
    };
    let numbers: Vec<&str> = core.split('.').collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    numbers.len() == 3
        && numbers.iter().all(|n| digits(n))
        && digits(rc)
        && (rc == "0" || !rc.starts_with('0'))
}

// ---- what the screens show ------------------------------------------------------

/// The Updates card's primary button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Install,
    Download,
}

/// The Updates card (`PanelState` in `ui/update/types.slint`).
#[derive(Debug, Clone, PartialEq)]
pub struct PanelView {
    pub status: String,
    pub notes: Vec<Note>,
    pub poll: String,
    pub action: Action,
    pub action_text: String,
    pub action_busy: bool,
    pub check_text: String,
    pub checking: bool,
    pub auto_check: bool,
    pub in_app: bool,
    pub auto_install: bool,
    pub auto_install_enabled: bool,
    pub blocked: String,
    pub hint: String,
    pub beta_offered: bool,
    pub beta: bool,
    pub beta_hint: String,
    pub manual_hint: String,
}

/// The phases of the full-window screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Downloading,
    Restarting,
    Error,
}

/// The full-window update screen (`OverlayState`).
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayView {
    pub phase: Phase,
    pub title: String,
    pub detail: String,
    pub progress: f32,
    pub indeterminate: bool,
    pub notes_title: String,
    pub notes: Vec<Note>,
    pub hint: String,
}

/// The "What's new" line (`BannerState`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerView {
    pub text: String,
}

/// The top bar's "Update v…" button (`.update-available-button`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopbarView {
    pub text: String,
    /// Today's `title`: what the button does.
    pub hint: String,
}

/// The three switches of the Updates card, as the settings store names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSetting {
    /// "Automatically check for updates" (`autoUpdateCheckEnabled`).
    AutoCheck,
    /// "Install updates automatically" (`autoInstallUpdates`).
    AutoInstall,
    /// "Get beta versions" (`betaUpdates`).
    Beta,
}

impl UpdateSetting {
    /// The setting's key in a settings patch.
    pub fn key(self) -> &'static str {
        match self {
            Self::AutoCheck => "autoUpdateCheckEnabled",
            Self::AutoInstall => "autoInstallUpdates",
            Self::Beta => "betaUpdates",
        }
    }
}

/// The stored values of those switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateSettings {
    pub auto_check: bool,
    pub auto_install: bool,
    pub beta: bool,
}

impl Default for UpdateSettings {
    /// What the engine stores for a new install (`AppSettings`): automatic
    /// checks and installs on, beta versions off.
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_install: true,
            beta: false,
        }
    }
}

/// "Downloading update... 42%", the Updates card's status line while an
/// install runs (`installStatusFrom`).
pub fn install_status(activity: Option<&UpdateActivity>) -> Option<String> {
    match activity? {
        UpdateActivity::Downloading { percent, .. } => Some(match percent {
            None => "Downloading update...".to_string(),
            Some(percent) => format!("Downloading update... {}%", percent.round() as i64),
        }),
        UpdateActivity::Waiting { .. } => {
            Some("Ready. Installs when your dictation finishes.".to_string())
        }
        UpdateActivity::Installing { .. } => {
            Some("Installing... the app will restart.".to_string())
        }
        _ => None,
    }
}

/// The full-window screen for an install nobody clicked, or `None`
/// (`overlayStateFrom`, then the component's own wording).
pub fn overlay_for(activity: &UpdateActivity, notes: Option<&str>) -> Option<OverlayView> {
    let (phase, version, percent, message): (Phase, Option<&str>, Option<f64>, Option<String>) =
        match activity {
            UpdateActivity::Downloading {
                version,
                percent,
                automatic: true,
            } => (Phase::Downloading, version.as_deref(), *percent, None),
            UpdateActivity::Waiting {
                version,
                automatic: true,
            } => (Phase::Preparing, Some(version.as_str()), None, None),
            UpdateActivity::Installing {
                version,
                automatic: true,
            } => (Phase::Restarting, Some(version.as_str()), None, None),
            UpdateActivity::Failed {
                version,
                message,
                automatic: true,
            } => (
                Phase::Error,
                version.as_deref(),
                None,
                Some(format!(
                    "{message} You can still install it from General, under Updates."
                )),
            ),
            _ => return None,
        };
    let failed = phase == Phase::Error;
    let version_label = version.map(|v| format!("v{v}")).unwrap_or_default();
    let title = if failed {
        "Update paused"
    } else if phase == Phase::Restarting {
        "Restarting Scribe\u{2026}"
    } else {
        "Updating Scribe\u{2026}"
    };
    let detail = match phase {
        Phase::Preparing => "Getting the latest version ready\u{2026}".to_string(),
        Phase::Downloading => {
            let name = if version_label.is_empty() {
                String::new()
            } else {
                format!(" {version_label}")
            };
            match percent {
                None => format!("Downloading update{name}\u{2026}"),
                Some(percent) => {
                    format!(
                        "Downloading update{name}\u{2026} {}%",
                        percent.round() as i64
                    )
                }
            }
        }
        Phase::Restarting => "Installing and restarting. This only takes a moment.".to_string(),
        Phase::Error => message.unwrap_or_default(),
    };
    let progress = match phase {
        Phase::Downloading => percent.map_or(0.0, |p| (p / 100.0).clamp(0.0, 1.0) as f32),
        Phase::Restarting => 1.0,
        _ => 0.0,
    };
    let indeterminate = !failed
        && (phase == Phase::Preparing || (phase == Phase::Downloading && percent.is_none()));
    let notes = if failed {
        Vec::new()
    } else {
        notes.map(parse_notes).unwrap_or_default()
    };
    let notes_title = if notes.is_empty() {
        String::new()
    } else if version_label.is_empty() {
        "What's new".to_string()
    } else {
        format!("What's new in {version_label}")
    };
    Some(OverlayView {
        phase,
        title: title.to_string(),
        detail,
        progress,
        indeterminate,
        notes_title,
        notes,
        hint: if failed {
            String::new()
        } else {
            "Scribe will reopen automatically when it\u{2019}s done.".to_string()
        },
    })
}

/// What the Updates card shows the user finding out: the engine's snapshot
/// and the card's own state (a manual check's answer, its error, whether
/// Install was clicked).
#[derive(Debug, Clone, Default)]
pub struct UpdateModel {
    snapshot: Option<UpdateSnapshot>,
    settings: UpdateSettings,
    /// The answer of the last "Check for updates" click.
    checked: Option<UpdateCheckResult>,
    error: Option<String>,
    checking: bool,
    /// The activity when Install was clicked (`None` outside: not clicked);
    /// the click counts as "installing" until that state moves on.
    clicked_during: Option<Option<UpdateActivity>>,
    /// The failed install whose "Continue" was pressed.
    dismissed: Option<String>,
    /// The version whose "What's new" line is pending, and its notes.
    whats_new: Option<(String, String)>,
    /// Where the clock is, for "last checked" (the user's zone).
    offset: Option<FixedOffset>,
}

impl UpdateModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// What today's web view has to be fed to show the same state, for the
    /// side-by-side comparison (`native/gallery/web/update-compare.mjs`): the
    /// engine's snapshot, the switches, and what the card itself holds (a
    /// manual check's answer or refusal, a check under way, a click on
    /// Install, the pending "What's new" version).
    pub fn describe(&self) -> serde_json::Value {
        serde_json::json!({
            "snapshot": self.snapshot,
            "settings": {
                "autoUpdateCheckEnabled": self.settings.auto_check,
                "autoInstallUpdates": self.settings.auto_install,
                "betaUpdates": self.settings.beta,
            },
            "checked": self.checked,
            "error": self.error,
            "checking": self.checking,
            "clickedDuring": self.clicked_during,
            "whatsNewVersion": self.whats_new.as_ref().map(|(v, _)| v),
        })
    }

    /// The zone "last checked" is shown in. Without one it is the system's.
    pub fn set_utc_offset(&mut self, offset: FixedOffset) {
        self.offset = Some(offset);
    }

    pub fn set_snapshot(&mut self, snapshot: UpdateSnapshot) {
        self.snapshot = Some(snapshot);
    }

    pub fn snapshot(&self) -> Option<&UpdateSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn set_settings(&mut self, settings: UpdateSettings) {
        self.settings = settings;
    }

    pub fn settings(&self) -> UpdateSettings {
        self.settings
    }

    pub fn set(&mut self, setting: UpdateSetting, value: bool) {
        match setting {
            UpdateSetting::AutoCheck => self.settings.auto_check = value,
            UpdateSetting::AutoInstall => self.settings.auto_install = value,
            UpdateSetting::Beta => self.settings.beta = value,
        }
    }

    /// A card is pending for `version`, with these notes; the line shows only
    /// when the build carries notes for it (`bundledNotes`).
    pub fn set_whats_new(&mut self, version: Option<String>) {
        self.whats_new = version.and_then(|v| bundled_notes(&v).map(|notes| (v, notes)));
    }

    /// Like [`Self::set_whats_new`], with the notes given (tests, pictures).
    pub fn set_whats_new_with(&mut self, version: &str, notes: &str) {
        self.whats_new = Some((version.to_string(), notes.to_string()));
    }

    pub fn whats_new_version(&self) -> Option<&str> {
        self.whats_new.as_ref().map(|(v, _)| v.as_str())
    }

    pub fn dismiss_whats_new(&mut self) {
        self.whats_new = None;
    }

    /// The manual check starts. `false` when one is already running.
    pub fn begin_check(&mut self) -> bool {
        if self.checking {
            return false;
        }
        self.checking = true;
        self.error = None;
        self.checked = None;
        true
    }

    pub fn finish_check(&mut self, result: Result<UpdateCheckResult, CommandError>) {
        match result {
            Ok(found) => self.checked = Some(found),
            Err(error) => self.error = Some(error_text(&error)),
        }
        self.checking = false;
    }

    fn activity(&self) -> Option<&UpdateActivity> {
        self.snapshot.as_ref().map(|s| &s.activity)
    }

    fn installing(&self) -> bool {
        let requested = self
            .clicked_during
            .as_ref()
            .is_some_and(|during| during.as_ref() == self.activity());
        requested
            || matches!(
                self.activity(),
                Some(
                    UpdateActivity::Downloading { .. }
                        | UpdateActivity::Waiting { .. }
                        | UpdateActivity::Installing { .. }
                )
            )
    }

    /// Install was clicked. `false` when an install is already running.
    pub fn begin_install(&mut self) -> bool {
        if self.installing() {
            return false;
        }
        self.clicked_during = Some(self.activity().cloned());
        self.error = None;
        true
    }

    pub fn install_refused(&mut self, error: &CommandError) {
        self.error = Some(error_text(error));
        self.clicked_during = None;
    }

    /// "Continue" on a failed automatic install.
    pub fn dismiss_overlay(&mut self) {
        self.dismissed = self.activity().map(|a| format!("{a:?}"));
    }

    fn in_app(&self) -> bool {
        self.snapshot
            .as_ref()
            .map_or(cfg!(windows), |s| s.install_in_app)
    }

    /// The newest release the card offers: a manual check's answer first,
    /// else the engine's. A beta version found while "Get beta versions" was
    /// on is not offered once it is off.
    fn found(&self) -> Option<UpdateCheckResult> {
        let found = self.checked.clone().or_else(|| {
            let snapshot = self.snapshot.as_ref()?;
            let available = snapshot.available.as_ref()?;
            Some(UpdateCheckResult {
                current_version: snapshot.current_version.clone(),
                latest_version: available.version.clone(),
                update_available: true,
                release_url: available.release_url.clone(),
                release_notes: available.notes.clone(),
            })
        })?;
        if found.update_available && !self.settings.beta && is_beta_version(&found.latest_version) {
            return None;
        }
        Some(found)
    }

    /// The release the Install or Download button is for, and its URL.
    pub fn offered(&self) -> Option<(String, String)> {
        self.found()
            .filter(|f| f.update_available)
            .map(|f| (f.latest_version, f.release_url))
    }

    fn last_checked(&self, ms: i64) -> String {
        let utc: DateTime<Utc> = Utc.timestamp_millis_opt(ms).single().unwrap_or_default();
        let time = match self.offset {
            Some(offset) => utc
                .with_timezone(&offset)
                .format("%-I:%M:%S %p")
                .to_string(),
            None => utc
                .with_timezone(&chrono::Local)
                .format("%-I:%M:%S %p")
                .to_string(),
        };
        format!(" \u{b7} last checked {time}")
    }

    /// The Updates card.
    pub fn panel(&self) -> PanelView {
        let settings = self.settings;
        let found = self.found();
        let in_app = self.in_app();
        let msi = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.manual_reason == Some(ManualReason::Msi));
        let installing = self.installing();
        let install_error = match self.activity() {
            Some(UpdateActivity::Failed {
                message,
                automatic: false,
                ..
            }) => Some(message.clone()),
            _ => None,
        };
        let status = self
            .error
            .clone()
            .or_else(|| install_status(self.activity()))
            .or(install_error)
            .unwrap_or_else(|| match &found {
                Some(f) if f.update_available => format!(
                    "You're on an old version. v{} is available.",
                    f.latest_version
                ),
                Some(_) => "You're on the latest version.".to_string(),
                None => "Scribe checks GitHub for new versions.".to_string(),
            });
        let offered = found.as_ref().filter(|f| f.update_available);
        let notes = offered
            .and_then(|f| f.release_notes.as_deref())
            .filter(|n| !n.is_empty())
            .map(parse_notes)
            .unwrap_or_default();
        let (action, action_text) = match offered {
            Some(f) if in_app => (
                Action::Install,
                if installing {
                    "Installing...".to_string()
                } else {
                    format!("Install v{}", f.latest_version)
                },
            ),
            Some(f) => (Action::Download, format!("Download v{}", f.latest_version)),
            None => (Action::None, String::new()),
        };
        let last = self
            .snapshot
            .as_ref()
            .and_then(|s| s.last_checked)
            .filter(|ms| *ms != 0);
        let poll = format!(
            "{}{}",
            if settings.auto_check {
                "Checks automatically"
            } else {
                "Automatic checks are off"
            },
            last.map(|ms| self.last_checked(ms)).unwrap_or_default()
        );
        let beta_offered = self.snapshot.as_ref().is_some_and(|s| s.beta_channel);
        PanelView {
            status,
            notes,
            poll,
            action,
            action_text,
            action_busy: installing,
            check_text: if self.checking {
                "Checking...".to_string()
            } else {
                "Check for updates".to_string()
            },
            checking: self.checking,
            auto_check: settings.auto_check,
            in_app,
            auto_install: settings.auto_install,
            auto_install_enabled: settings.auto_check,
            blocked: if settings.auto_check {
                String::new()
            } else {
                "Off because Automatically check for updates is off.".to_string()
            },
            hint: "Installs new versions on launch, with a Scribe screen and no Windows installer popups."
                .to_string(),
            beta_offered,
            beta: settings.beta,
            beta_hint: if settings.beta {
                "You get the next version early, before it is final. Turn this off to go back to regular releases: Scribe keeps this version until a regular release is newer."
            } else {
                "Try the next version early, before it is final. Beta versions update like regular ones, and the final release replaces them."
            }
            .to_string(),
            manual_hint: if msi && !in_app {
                "This copy was installed with the MSI package, so Scribe doesn't install updates itself. Download the new MSI from the release and run it."
                    .to_string()
            } else {
                String::new()
            },
        }
    }

    /// The full-window screen, while an install nobody clicked runs or has
    /// failed and was not dismissed.
    pub fn overlay(&self) -> Option<OverlayView> {
        let snapshot = self.snapshot.as_ref()?;
        if self.dismissed.as_deref() == Some(format!("{:?}", snapshot.activity).as_str()) {
            return None;
        }
        let notes = snapshot
            .available
            .as_ref()
            .and_then(|a| a.notes.as_deref())
            .filter(|n| !n.is_empty());
        overlay_for(&snapshot.activity, notes)
    }

    /// The top bar's "Update v…" button, while the engine knows of a newer
    /// release (`updateInfoFrom`: the engine's offer, whatever the card's
    /// own check found).
    pub fn topbar(&self) -> Option<TopbarView> {
        let snapshot = self.snapshot.as_ref()?;
        let version = &snapshot.available.as_ref()?.version;
        Some(TopbarView {
            text: format!("Update v{version}"),
            hint: format!(
                "Scribe v{version} is available. Open General to {} it",
                if snapshot.install_in_app {
                    "install"
                } else {
                    "download"
                }
            ),
        })
    }

    /// The "What's new" line, while its card is pending.
    pub fn banner(&self) -> Option<BannerView> {
        let (version, _) = self.whats_new.as_ref()?;
        Some(BannerView {
            text: format!("What's new in {}", short_version(version)),
        })
    }
}

/// The sentence for a command's refusal (`commandErrorMessage`).
fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

// ---- the engine's commands ------------------------------------------------------

/// What the screens ask of the engine: the commands the web view invokes
/// (`update_state`, `update_check`, `update_install`, `whats_new_pending`,
/// `dismiss_whats_new`, `open_release_page` and the settings patch), and
/// nothing else. [`CoreUpdates`] is the real one; tests give a fake.
pub trait UpdateEngine: Send + Sync + 'static {
    fn snapshot(&self) -> UpdateSnapshot;
    /// Checks the feed. `background` is the window's focus check, which
    /// honors "Automatically check for updates".
    fn check(&self, background: bool) -> Result<UpdateCheckResult, CommandError>;
    /// Starts installing the newest update; returns at once, and progress
    /// arrives as `CoreEvent::UpdateState`.
    fn install(&self) -> Result<(), CommandError>;
    fn whats_new_pending(&self) -> Result<Option<String>, CommandError>;
    fn dismiss_whats_new(&self, version: &str) -> Result<(), CommandError>;
    fn open_release_page(&self, url: &str) -> Result<(), CommandError>;
    fn settings(&self) -> Result<UpdateSettings, CommandError>;
    fn set_setting(&self, setting: UpdateSetting, value: bool) -> Result<(), CommandError>;
}

/// The code of [`CoreUpdates::install`]'s refusal in a copy started without
/// `--updates`.
pub const INSTALLS_OFF: &str = "updates_off";

/// What the card says when Install is clicked in a copy started without
/// `--updates`.
pub const INSTALLS_OFF_MESSAGE: &str =
    "Installing updates is off in this copy. Start it with --updates to install.";

/// The real engine's answers.
pub struct CoreUpdates {
    core: Core,
    installs: bool,
}

impl CoreUpdates {
    /// `installs` is on in the installed copy, and in a test copy with
    /// `--updates` (`ThisCopy::updates`): without it, Install is refused
    /// before anything is downloaded, so a test copy never fetches a setup,
    /// never writes an install record and never exits for a setup. Checks
    /// still run (they read the feed and write nothing).
    pub fn new(core: Core, installs: bool) -> Self {
        Self { core, installs }
    }

    /// Whether Install acts (it is not refused with [`INSTALLS_OFF`]).
    pub fn installs(&self) -> bool {
        self.installs
    }
}

impl UpdateEngine for CoreUpdates {
    fn snapshot(&self) -> UpdateSnapshot {
        self.core.updates().snapshot(self.core.host().as_ref())
    }

    fn check(&self, background: bool) -> Result<UpdateCheckResult, CommandError> {
        updates::check_now(&self.core, background)
    }

    fn install(&self) -> Result<(), CommandError> {
        if !self.installs {
            log::info!("Install refused: updates are off in this copy (start it with --updates)");
            return Err(CommandError::new(INSTALLS_OFF, INSTALLS_OFF_MESSAGE));
        }
        updates::start_install(&self.core)
    }

    fn whats_new_pending(&self) -> Result<Option<String>, CommandError> {
        scribe_core::release_notes::pending_version(&self.core)
    }

    fn dismiss_whats_new(&self, version: &str) -> Result<(), CommandError> {
        let version = version.trim();
        if version.is_empty() || version.len() > 64 {
            return Err(CommandError::new("invalid_version", "Invalid app version."));
        }
        self.core
            .backend()
            .db()?
            .set_whats_new_seen_version(version)
    }

    fn open_release_page(&self, url: &str) -> Result<(), CommandError> {
        // A page of Scribe's repository only, as the browser will resolve
        // it (the Tauri shell's `open_release_page` runs the same rule).
        let url = scribe_desktop::open::release_link(url)
            .map_err(|_| CommandError::new("invalid_url", "Refusing to open a non-release URL."))?;
        self.core
            .host()
            .open_url(&url)
            .map_err(|error| CommandError::new("open_url_failed", error))
    }

    fn settings(&self) -> Result<UpdateSettings, CommandError> {
        let settings = self.core.backend().db()?.get_settings()?;
        Ok(UpdateSettings {
            auto_check: settings.auto_update_check_enabled,
            auto_install: settings.auto_install_updates,
            beta: settings.beta_updates,
        })
    }

    fn set_setting(&self, setting: UpdateSetting, value: bool) -> Result<(), CommandError> {
        let mut patch = serde_json::Map::new();
        patch.insert(setting.key().to_string(), value.into());
        scribe_core::settings_store::patch_settings_now(&self.core, &patch).map(|_| ())
    }
}

// ---- the screens' controller ------------------------------------------------------

type Hook = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    engine: Arc<dyn UpdateEngine>,
    model: Mutex<UpdateModel>,
    changed: Mutex<Option<Hook>>,
    open_notes: Mutex<Option<Hook>>,
}

/// The model, the engine behind it, and the user's actions. Clones share
/// one state.
#[derive(Clone)]
pub struct UpdateScreens {
    inner: Arc<Inner>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl UpdateScreens {
    pub fn new(engine: Arc<dyn UpdateEngine>) -> Self {
        let mut model = UpdateModel::new();
        model.set_snapshot(engine.snapshot());
        Self {
            inner: Arc::new(Inner {
                engine,
                model: Mutex::new(model),
                changed: Mutex::new(None),
                open_notes: Mutex::new(None),
            }),
        }
    }

    /// Called (on any thread) each time the state the screens show changes.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    /// Called when "See what changed" is chosen: the frame opens About's
    /// release notes. The banner is dismissed with it.
    pub fn on_open_release_notes(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.open_notes) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> UpdateModel {
        lock(&self.inner.model).clone()
    }

    fn notify(&self) {
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    fn change(&self, edit: impl FnOnce(&mut UpdateModel)) {
        edit(&mut lock(&self.inner.model));
        self.notify();
    }

    /// An engine event: the updater's state is kept current from it.
    pub fn on_event(&self, event: &CoreEvent) {
        if let CoreEvent::UpdateState(snapshot) = event {
            let snapshot = snapshot.clone();
            self.change(|model| model.set_snapshot(snapshot));
        }
    }

    /// Reads what the screens start from: the stored switches and whether a
    /// "What's new" card is pending. Blocks (the database); run it off the
    /// interface thread.
    pub fn load(&self) {
        let engine = &self.inner.engine;
        let snapshot = engine.snapshot();
        let settings = engine.settings();
        let pending = engine.whats_new_pending();
        if let Err(error) = &settings {
            log::warn!(
                "The update screens could not read the settings: {}",
                error.message
            );
        }
        if let Err(error) = &pending {
            log::warn!(
                "The update screens could not read the What's new card: {}",
                error.message
            );
        }
        self.change(|model| {
            model.set_snapshot(snapshot);
            if let Ok(settings) = settings {
                model.set_settings(settings);
            }
            model.set_whats_new(pending.ok().flatten());
        });
    }

    /// "Check for updates": asks the engine off the interface thread.
    pub fn check(&self) {
        let this = self.clone();
        std::thread::spawn(move || this.check_now());
    }

    /// [`Self::check`] on this thread.
    pub fn check_now(&self) {
        if !lock(&self.inner.model).begin_check() {
            return;
        }
        self.notify();
        let result = self.inner.engine.check(false);
        self.change(|model| model.finish_check(result));
    }

    /// The window came to the front: the engine's own check, which honors
    /// "Automatically check for updates" and announces a new version. The
    /// card does not show its answer; the state event does.
    pub fn focus_check(&self) {
        let engine = self.inner.engine.clone();
        std::thread::spawn(move || {
            if let Err(error) = engine.check(true) {
                log::debug!("The focus update check failed: {}", error.message);
            }
        });
    }

    /// "Install v...": the engine downloads, verifies and installs, and its
    /// state says how far it got.
    pub fn install(&self) {
        let this = self.clone();
        std::thread::spawn(move || this.install_now());
    }

    /// [`Self::install`] on this thread.
    pub fn install_now(&self) {
        if !lock(&self.inner.model).begin_install() {
            return;
        }
        self.notify();
        if let Err(error) = self.inner.engine.install() {
            self.change(|model| model.install_refused(&error));
        }
    }

    /// "Download v...": the release page, for a copy that cannot install.
    pub fn download(&self) {
        let url = lock(&self.inner.model).offered().map(|(_, url)| url);
        self.open_release(&url.unwrap_or_else(|| updates::RELEASES_PAGE_URL.to_string()));
    }

    /// "View releases".
    pub fn view_releases(&self) {
        self.open_release(RELEASES_URL);
    }

    /// A link in the release notes: opened in the default browser through
    /// the same command as the release page (an address on Scribe's GitHub
    /// only). Today's says nothing when it cannot (`.catch(() => {})`), so
    /// this only logs.
    pub fn open_note_link(&self, url: &str) {
        let engine = self.inner.engine.clone();
        let url = url.to_string();
        std::thread::spawn(move || {
            if let Err(error) = engine.open_release_page(&url) {
                log::warn!("A release notes link did not open: {}", error.message);
            }
        });
    }

    fn open_release(&self, url: &str) {
        let this = self.clone();
        let url = url.to_string();
        std::thread::spawn(move || {
            if let Err(error) = this.inner.engine.open_release_page(&url) {
                this.change(|model| model.error = Some(error_text(&error)));
            }
        });
    }

    /// A switch was flipped: shown at once, then stored; refused, it goes
    /// back and the card says why.
    pub fn set_setting(&self, setting: UpdateSetting, value: bool) {
        let this = self.clone();
        let before = lock(&self.inner.model).settings();
        self.change(|model| model.set(setting, value));
        std::thread::spawn(move || this.store_setting(setting, value, before));
    }

    /// Stores a switch on this thread; used by [`Self::set_setting`].
    pub fn store_setting(&self, setting: UpdateSetting, value: bool, before: UpdateSettings) {
        if let Err(error) = self.inner.engine.set_setting(setting, value) {
            self.change(|model| {
                model.set_settings(before);
                model.error = Some(error_text(&error));
            });
        }
    }

    /// "Continue" on a failed automatic install.
    pub fn dismiss_overlay(&self) {
        self.change(UpdateModel::dismiss_overlay);
    }

    /// The "What's new" line's close button.
    pub fn dismiss_whats_new(&self) {
        let version = lock(&self.inner.model)
            .whats_new_version()
            .map(str::to_string);
        self.change(UpdateModel::dismiss_whats_new);
        if let Some(version) = version {
            let engine = self.inner.engine.clone();
            std::thread::spawn(move || {
                if let Err(error) = engine.dismiss_whats_new(&version) {
                    log::warn!(
                        "Could not remember the dismissed What's new card: {}",
                        error.message
                    );
                }
            });
        }
    }

    /// "See what changed": About's release notes open, and the line is
    /// dismissed.
    pub fn open_whats_new(&self) {
        let hook = lock(&self.inner.open_notes).clone();
        if let Some(hook) = hook {
            hook();
        }
        self.dismiss_whats_new();
    }
}

// ---- onto the screens ----------------------------------------------------------

/// The fewest characters a word needs before it can be wider than a line
/// of notes: the narrowest notes are about 300 px wide, and no 13 px
/// character is wider than 13 px, so a shorter word always fits. A shorter
/// word that somehow did not would wrap as one plain text.
pub const LONG_FROM: usize = 20;
/// The most characters a long word is drawn one by one in its own style
/// (each about eight elements); a longer one wraps as one plain text.
pub const LONG_CAP: usize = 256;

/// One run for Slint; a link gets the next of the notes' link numbers
/// (`links`), the place it has in their Tab order, and every other run -1.
fn note_run(run: Run, links: &mut i32) -> NoteRun {
    let link = run.kind == InlineKind::Link;
    let link_index = if link {
        *links += 1;
        *links - 1
    } else {
        -1
    };
    NoteRun {
        kind: match run.kind {
            InlineKind::Text => NoteRunKind::Plain,
            InlineKind::Strong => NoteRunKind::Strong,
            InlineKind::Code => NoteRunKind::Code,
            InlineKind::Link => NoteRunKind::Link,
        },
        text: run.text.into(),
        space: run.space,
        url: run.url.into(),
        opens: run.opens,
        closes: run.closes,
        link_index,
    }
}

/// A note's words for Slint, its links numbered on from `links`.
fn note_words(text: &str, uppercase: bool, links: &mut i32) -> ModelRc<NoteWord> {
    let words = words(&parse_inline(text), uppercase);
    let count = words.len();
    ModelRc::new(VecModel::from(
        words
            .into_iter()
            .enumerate()
            .map(|(i, word)| {
                let link = word.runs.iter().any(|r| r.kind == InlineKind::Link);
                // A word with a link never wraps inside (its button is one
                // piece), so it needs no characters; nor does a word too
                // short to be wider than a line. A word past the cap wraps
                // as one plain text (`flow.slint`), so a 2,000-character
                // token does not build thousands of elements.
                let graphemes = {
                    use unicode_segmentation::UnicodeSegmentation as _;
                    word.text().graphemes(true).count()
                };
                let characters = if link || !(LONG_FROM..=LONG_CAP).contains(&graphemes) {
                    Vec::new()
                } else {
                    word.characters()
                        .into_iter()
                        .map(|run| note_run(run, &mut -1))
                        .collect()
                };
                let text = word.text().into();
                let mut runs = word.runs.into_iter().map(|run| note_run(run, links));
                let first = runs.next().unwrap_or_default();
                let rest = runs.collect::<Vec<_>>();
                // An empty list is no list at all, not one made per word.
                let list = |runs: Vec<NoteRun>| {
                    if runs.is_empty() {
                        ModelRc::default()
                    } else {
                        ModelRc::new(VecModel::from(runs))
                    }
                };
                NoteWord {
                    text,
                    link,
                    chars: list(characters),
                    first,
                    rest: list(rest),
                    last: i + 1 == count,
                }
            })
            .collect::<Vec<_>>(),
    ))
}

/// Notes handed to the screens, their Slint model and how many links they
/// have.
type NoteModel = (Vec<Note>, ModelRc<NoteLine>, i32);

thread_local! {
    /// The notes last handed to the screens, with their Slint model: notes
    /// that have not changed are handed over as the same model, so the
    /// screens keep their lines and links (and a focused link its focus)
    /// when only something else changed, such as a download's percent. A
    /// new model would make Slint build every line again, and the link
    /// that had the keyboard focus would lose it.
    static NOTE_MODELS: std::cell::RefCell<Vec<NoteModel>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The notes for Slint, and how many links they have: the same model as
/// last time for the same notes (on the interface thread, where the
/// screens are shown).
fn lines(notes: &[Note]) -> (ModelRc<NoteLine>, i32) {
    // The card and the full-window screen can show two sets of notes at
    // once; a few more are kept for a set that comes back.
    const KEPT: usize = 4;
    NOTE_MODELS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some(at) = kept.iter().position(|(n, _, _)| n.as_slice() == notes) {
            let entry = kept.remove(at);
            let found = (entry.1.clone(), entry.2);
            kept.push(entry);
            return found;
        }
        let (model, links) = build_lines(notes);
        if kept.len() == KEPT {
            kept.remove(0);
        }
        kept.push((notes.to_vec(), model.clone(), links));
        (model, links)
    })
}

/// Notes as the screens draw them, built fresh and kept nowhere: for a
/// page (About) that draws many sets of notes and drops them when it
/// closes, which must neither push the screens' kept notes out of
/// `NOTE_MODELS` nor stay alive in it after the page is gone.
pub fn note_model(notes: &[Note]) -> ModelRc<NoteLine> {
    build_lines(notes).0
}

fn build_lines(notes: &[Note]) -> (ModelRc<NoteLine>, i32) {
    let mut links = 0;
    let lines = notes
        .iter()
        .map(|note| {
            let (kind, text) = match note {
                Note::Heading(text) => (NoteKind::Heading, text),
                Note::Paragraph(text) => (NoteKind::Paragraph, text),
                Note::Bullet(text) => (NoteKind::Bullet, text),
            };
            // A heading's `text-transform: uppercase`, which Slint has
            // no property for.
            let uppercase = kind == NoteKind::Heading;
            let plain = strip_inline(text);
            NoteLine {
                kind,
                text: if uppercase {
                    plain.to_uppercase()
                } else {
                    plain
                }
                .into(),
                words: note_words(text, uppercase, &mut links),
            }
        })
        .collect::<Vec<_>>();
    (ModelRc::new(VecModel::from(lines)), links)
}

/// The card's state for Slint.
pub fn panel_state(view: &PanelView) -> PanelState {
    let (notes_model, notes_links) = lines(&view.notes);
    PanelState {
        status: view.status.as_str().into(),
        notes: notes_model,
        notes_links,
        poll: view.poll.as_str().into(),
        action: match view.action {
            Action::None => UpdateAction::None,
            Action::Install => UpdateAction::Install,
            Action::Download => UpdateAction::Download,
        },
        action_text: view.action_text.as_str().into(),
        action_busy: view.action_busy,
        check_text: view.check_text.as_str().into(),
        checking: view.checking,
        auto_check: view.auto_check,
        in_app: view.in_app,
        auto_install: view.auto_install,
        auto_install_enabled: view.auto_install_enabled,
        blocked: view.blocked.as_str().into(),
        hint: view.hint.as_str().into(),
        beta_offered: view.beta_offered,
        beta: view.beta,
        beta_hint: view.beta_hint.as_str().into(),
        manual_hint: view.manual_hint.as_str().into(),
    }
}

/// The full-window screen's state for Slint.
pub fn overlay_state(view: &OverlayView) -> OverlayState {
    let (notes, links) = lines(&view.notes);
    OverlayState {
        phase: match view.phase {
            Phase::Preparing => OverlayPhase::Preparing,
            Phase::Downloading => OverlayPhase::Downloading,
            Phase::Restarting => OverlayPhase::Restarting,
            Phase::Error => OverlayPhase::Error,
        },
        title: view.title.as_str().into(),
        detail: view.detail.as_str().into(),
        progress: view.progress,
        indeterminate: view.indeterminate,
        notes_title: view.notes_title.as_str().into(),
        notes,
        links,
        hint: view.hint.as_str().into(),
    }
}

/// Hands the window the screens' state: the card always, the line and the
/// full-window screen while there is one.
pub fn show(ui: &UpdateProofWindow, model: &UpdateModel) {
    ui.set_panel_state(panel_state(&model.panel()));
    match model.banner() {
        Some(banner) => {
            ui.set_banner_state(BannerState {
                text: banner.text.as_str().into(),
            });
            ui.set_show_banner(true);
        }
        None => ui.set_show_banner(false),
    }
    match model.overlay() {
        Some(overlay) => {
            ui.set_overlay_state(overlay_state(&overlay));
            ui.set_show_overlay(true);
        }
        None => ui.set_show_overlay(false),
    }
}

/// Hands the main window's update slots (`FrameSlots`, `ui/frame/slots.slint`)
/// what they show: the Updates card (General), and the "What's new" line, the
/// top bar's update button and the full-window screen, each only while there
/// is one.
pub fn show_in_frame(ui: &ScribeWindow, model: &UpdateModel) {
    let slots = ui.global::<FrameSlots>();
    // The Updates card, which General places.
    slots.set_panel_state(panel_state(&model.panel()));
    match model.banner() {
        Some(banner) => {
            slots.set_banner_state(BannerState {
                text: banner.text.as_str().into(),
            });
            slots.set_banner_shown(true);
        }
        None => slots.set_banner_shown(false),
    }
    match model.topbar() {
        Some(topbar) => {
            slots.set_update_text(topbar.text.as_str().into());
            slots.set_update_hint(topbar.hint.as_str().into());
            slots.set_update_shown(true);
        }
        None => slots.set_update_shown(false),
    }
    match model.overlay() {
        Some(overlay) => {
            slots.set_overlay_state(overlay_state(&overlay));
            slots.set_overlay_shown(true);
        }
        None => slots.set_overlay_shown(false),
    }
}

/// Wires `ui` to `screens`: its callbacks become the user's actions, and
/// every change of the screens' state is shown on it. The first picture is
/// drawn before this returns.
pub fn bind(ui: &UpdateProofWindow, screens: &UpdateScreens) {
    show(ui, &screens.model());
    let weak = ui.as_weak();
    let shown = screens.clone();
    screens.on_change(move || {
        let weak = weak.clone();
        let model = shown.model();
        // The change may come from any thread; the screens are drawn on the
        // interface thread.
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                show(&ui, &model);
            }
        });
    });
    let s = screens.clone();
    ui.on_check(move || s.check());
    let s = screens.clone();
    ui.on_install(move || s.install());
    let s = screens.clone();
    ui.on_download(move || s.download());
    let s = screens.clone();
    ui.on_view_releases(move || s.view_releases());
    let s = screens.clone();
    ui.on_toggle_auto_check(move |on| s.set_setting(UpdateSetting::AutoCheck, on));
    let s = screens.clone();
    ui.on_toggle_auto_install(move |on| s.set_setting(UpdateSetting::AutoInstall, on));
    let s = screens.clone();
    ui.on_toggle_beta(move |on| s.set_setting(UpdateSetting::Beta, on));
    let s = screens.clone();
    ui.on_open_whats_new(move || s.open_whats_new());
    let s = screens.clone();
    ui.on_dismiss_whats_new(move || s.dismiss_whats_new());
    let s = screens.clone();
    ui.on_dismiss_overlay(move || s.dismiss_overlay());
    let s = screens.clone();
    ui.global::<NoteLinks>()
        .on_open(move |url| s.open_note_link(&url));
}

pub mod fixtures;

#[cfg(test)]
mod tests;
