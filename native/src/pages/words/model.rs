//! What the Words page shows, decided as today's page decides it, with no
//! toolkit in it: the three cards of `WordsPage` (`app/src/views/pages.tsx`),
//! Custom words (`components/CustomWords.tsx`), Filler words
//! (`FillerSettings` in `views/Settings.tsx`) and Replacements
//! (`components/Replacements.tsx`, `lib/replacementSets.ts`), and how a
//! setting is saved (`updateSettings` in `app/src/App.tsx`): the value shows
//! at once, the controls that save wait while it runs, the stored settings
//! come back, and a refused save puts the value back and says why on the
//! error line (today's `saveError`).

use scribe_core::{
    error::CommandError,
    prompt_budget::{
        HINT_CHAR_LIMIT, hint_as_sentence, hint_length, offers_sentence, trim_hint_to_chars,
    },
    replacements_file::{self, AddReport, ReplacementsInfo},
    text_replace::TextReplacement,
};

use super::engine::{PAUSE_MAX_MS, PAUSE_MIN_MS, Patch, WordsSettings};
use super::suggestions::{Suggestions, SuggestionsView};

/// The pasted entries the preview lists, at most, and the errors it names.
const PREVIEW_ROWS: usize = 50;
const PREVIEW_ERRORS: usize = 5;

/// Today's `commandErrorMessage` for the page's commands (`Replacements.tsx`
/// and the settings saves in `App.tsx`): a mapped code's friendly sentence,
/// else the message, else the code.
pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

/// The filler list as the field shows it (`settings.fillerWords.join(", ")`).
pub fn filler_text(words: &[String]) -> String {
    words.join(", ")
}

/// The filler field's text as a list: split at commas and white space,
/// lowercased, each word once, in order (`parseFillerWords`). Matching is
/// one transcribed word at a time, so "you know" becomes two words.
pub fn parse_filler_words(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| c == ',' || c.is_whitespace()) {
        let word = part.trim().to_lowercase();
        if !word.is_empty() && !out.contains(&word) {
            out.push(word);
        }
    }
    out
}

/// A duration as the pause field's hint says it (`formatMsReadable`):
/// "0.3 s", "1 s", "1 min 5 s".
pub fn readable_ms(ms: u64) -> String {
    if ms == 0 {
        return "0 s".into();
    }
    if ms < 60_000 {
        // `Number((ms / 1000).toFixed(1))`: the nearest tenth of the exact
        // value, the larger one on a tie (only `ms` ending in 250 or 750
        // is one), and no ".0".
        let tenths = if ms % 500 == 250 {
            ms / 100 + 1
        } else {
            format!("{:.1}", ms as f64 / 1000.0)
                .replace('.', "")
                .parse::<u64>()
                .unwrap_or(ms / 100)
        };
        return if tenths % 10 == 0 {
            format!("{} s", tenths / 10)
        } else {
            format!("{}.{} s", tenths / 10, tenths % 10)
        };
    }
    let minutes = ms / 60_000;
    let seconds = ((ms - minutes * 60_000) as f64 / 1000.0).round() as u64;
    if seconds > 0 {
        format!("{minutes} min {seconds} s")
    } else {
        format!("{minutes} min")
    }
}

/// The pause field's text with only its digits (what today's field keeps
/// of each keystroke).
pub fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// The pause the field commits (`MsInput`'s `commit`): `None` when the text
/// is no number (the field shows the stored value again); else the number,
/// rounded and held between 100 and 1500.
pub fn pause_of(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parsed: f64 = text.parse().ok()?;
    if !parsed.is_finite() {
        return None;
    }
    Some((parsed.round().max(PAUSE_MIN_MS as f64)).min(PAUSE_MAX_MS as f64) as u32)
}

/// What a pasted list holds (`parseReplacementLines`): its replacements,
/// and the lines that look like content but have no separator, by number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub pairs: Vec<TextReplacement>,
    pub errors: Vec<(usize, String)>,
}

/// JavaScript's `\s`.
fn space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Where `/\s*(?:sep)\s*/` first matches `line`: its start and end (byte
/// offsets), the leftmost start, the longest run of spaces before the
/// separator that still lets it match, as the regular expression does.
fn find_separator(line: &str, separators: &[&str]) -> Option<(usize, usize)> {
    let starts: Vec<usize> = line.char_indices().map(|(i, _)| i).collect();
    for &start in &starts {
        // The spaces from `start` on, longest first.
        let mut ends = vec![start];
        for (i, c) in line[start..].char_indices() {
            if !space(c) {
                break;
            }
            ends.push(start + i + c.len_utf8());
        }
        for &at in ends.iter().rev() {
            if let Some(sep) = separators.iter().find(|s| line[at..].starts_with(**s)) {
                let mut end = at + sep.len();
                for c in line[end..].chars() {
                    if !space(c) {
                        break;
                    }
                    end += c.len_utf8();
                }
                return Some((start, end));
            }
        }
    }
    None
}

/// A bullet or number at the start of a line ("- ", "* ", "• ", "+ ",
/// "1. ", "2) "), with the spaces after it.
fn strip_bullet(line: &str) -> &str {
    let rest = if let Some(rest) = line.strip_prefix(['-', '*', '\u{2022}', '+']) {
        rest
    } else {
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        match (digits > 0).then(|| &line[digits..]) {
            Some(rest) => match rest.strip_prefix(['.', ')']) {
                Some(rest) => rest,
                None => return line,
            },
            None => return line,
        }
    };
    let trimmed = rest.trim_start_matches(space);
    if trimmed.len() == rest.len() {
        // `\s+`: at least one space after the bullet.
        line
    } else {
        trimmed
    }
}

/// Spaces and quotes around a phrase dropped (`clean`).
fn clean(text: &str) -> String {
    const QUOTES: [char; 7] = [
        '"', '\'', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}', '`',
    ];
    text.trim_matches(space)
        .trim_matches(QUOTES)
        .trim_matches(space)
        .to_string()
}

/// Reads pasted replacements, one per line: "wrong -> right", "wrong =>
/// right", "wrong → right", "wrong = right", "wrong<TAB>right", or "wrong,
/// right" (the first comma). Bullets, numbering, quotes and surrounding
/// spaces are dropped; blank lines and comments (# or //) are skipped.
pub fn parse_replacement_lines(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    // `split(/\r?\n/)`.
    for (index, raw) in text.split('\n').enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let line = strip_bullet(raw.trim_matches(space));
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let found = find_separator(line, &["->", "=>", "\u{2192}", "=", "\t"])
            .or_else(|| find_separator(line, &[","]));
        let error = (index + 1, raw.trim_matches(space).to_string());
        let Some((start, end)) = found.filter(|(start, _)| *start > 0) else {
            parsed.errors.push(error);
            continue;
        };
        let from = clean(&line[..start]);
        let to = clean(&line[end..]);
        if from.is_empty() || to.is_empty() {
            parsed.errors.push(error);
            continue;
        }
        parsed.pairs.push(TextReplacement { from, to });
    }
    parsed
}

/// The heard phrase as replacements compare it.
fn heard_key(row: &TextReplacement) -> String {
    row.from.trim().to_lowercase()
}

/// The entries of `set` not already in `current`, by heard phrase
/// (`missingFrom`).
pub fn missing_from(current: &[TextReplacement], set: &[TextReplacement]) -> Vec<TextReplacement> {
    let have: Vec<String> = current.iter().map(heard_key).collect();
    set.iter()
        .filter(|row| !have.contains(&heard_key(row)))
        .cloned()
        .collect()
}

/// Replacements as text, one "wrong -> right" per line, for Copy all
/// (`formatReplacementLines`).
pub fn format_replacement_lines(rows: &[TextReplacement]) -> String {
    rows.iter()
        .filter(|row| !row.from.trim().is_empty() && !row.to.trim().is_empty())
        .map(|row| format!("{} -> {}", row.from.trim(), row.to.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Which setting row's "More" was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    Remove,
    Words,
    Pause,
}

impl More {
    /// The row's description as it opens, and the rest that "More" adds:
    /// the one place each is written.
    fn texts(self) -> (&'static str, &'static str) {
        match self {
            More::Remove => (
                "Remove \"um\" and \"uh\" when you pause around them.",
                "Fluent uses such as \"oh no\" or \"like this\" stay. Runs on this computer.",
            ),
            More::Words => (
                "Words to remove, separated by commas.",
                "Riskier ones such as oh, like and so are safe to add because of the pause check.",
            ),
            More::Pause => (
                "The pause around a filler before it goes.",
                "Lower removes more (100 to 1500 ms).",
            ),
        }
    }
}

/// With Parakeet: the note in the Custom words card, its first four words
/// in bold ("Not used by Parakeet.").
pub const PARAKEET_NOTE: &str =
    "Not used by Parakeet. Kept for Whisper models. Replacements work with every model.";

/// A paragraph as the kit's `FlowText` takes it: the whole text, and its
/// words when they are laid out one by one (empty: the text as one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    pub text: String,
    pub words: Vec<String>,
}

impl Paragraph {
    /// Laid out word by word, split at its spaces, where the browser may
    /// break it.
    pub fn by_words(text: &str) -> Self {
        Self {
            text: text.to_string(),
            words: text.split_whitespace().map(str::to_string).collect(),
        }
    }

    /// A row's description: shut, its first sentence with "More" after its
    /// last word; opened, the whole text as one.
    pub fn description(row: More, open: bool) -> Self {
        let (shut, rest) = row.texts();
        if open {
            Self {
                text: format!("{shut} {rest}"),
                words: Vec::new(),
            }
        } else {
            Self::by_words(shut)
        }
    }
}

/// A save the page asked for, and what to put back if it is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub patch: Patch,
    pub before: WordsSettings,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordsModel {
    /// The stored settings, with a save that is running shown already.
    pub settings: WordsSettings,
    /// The settings were read at least once.
    pub loaded: bool,
    /// A save is running: the switch, the pause and the hint's buttons wait
    /// (`savingSettings`).
    pub saving: bool,
    /// The last save's refusal; it stays until the next save starts, as
    /// today's `saveError` does.
    pub error: Option<String>,
    /// A field was left while a save ran.
    pub pending: bool,
    /// The pause was committed while a save ran: it is saved after it.
    pub pause_waiting: bool,

    /// Custom words as typed (`draft`), saved when the field loses the
    /// focus or the page closes.
    pub vocabulary: String,
    /// The filler words field as typed, saved the same way.
    pub filler_words: String,
    /// The pause field as typed (digits only), committed on Enter or when
    /// it loses the focus.
    pub pause: String,
    /// The rows whose "More" was opened.
    pub more: Vec<More>,
    /// The Advanced disclosure is open.
    pub advanced: bool,

    /// replacements.txt as Scribe last read it; `None` until the first
    /// answer.
    pub info: Option<ReplacementsInfo>,
    pub heard: String,
    pub written: String,
    pub query: String,
    /// The paste box: `None` while closed.
    pub importing: Option<String>,
    pub notice: Option<String>,
    pub replacements_error: Option<String>,
    /// `replacements_error` says the file could not be read: it goes at the
    /// next read that works.
    pub unread: bool,
    /// Copy all just copied: "Copied" for a moment. The number tells one
    /// copy's moment from the next.
    pub copied: Option<u64>,
    /// An add is running.
    pub busy: bool,
    /// The format guide's dialog is open.
    pub format_open: bool,

    /// The Suggestions card above the three.
    pub suggestions: Suggestions,
}

impl WordsModel {
    // ---- settings ----

    /// The stored settings were read or changed elsewhere (another window,
    /// Models). A save that is running wins: its answer comes next. A field
    /// follows the stored value when it changes, as today's `useEffect` on
    /// `value` does, which drops what was typed in it.
    pub fn follow(&mut self, settings: WordsSettings) {
        if self.saving {
            return;
        }
        self.show_settings(settings);
    }

    /// Shows `settings`; each field whose stored value changed takes it.
    fn show_settings(&mut self, settings: WordsSettings) {
        let before = self.loaded.then(|| self.settings.clone());
        self.loaded = true;
        if before
            .as_ref()
            .is_none_or(|b| b.vocabulary != settings.vocabulary)
        {
            self.vocabulary = settings.vocabulary.clone();
        }
        if before
            .as_ref()
            .is_none_or(|b| b.filler_words != settings.filler_words)
        {
            self.filler_words = filler_text(&settings.filler_words);
        }
        if before
            .as_ref()
            .is_none_or(|b| b.pause_ms != settings.pause_ms)
        {
            self.pause = settings.pause_ms.to_string();
        }
        self.settings = settings;
    }

    /// The page asks to save `patch`: shown at once, and the save to run, or
    /// `None` when nothing changes or a save is already running (a field
    /// left meanwhile is saved after it, `pending`).
    pub fn save(&mut self, patch: Patch) -> Option<Save> {
        let next = self.settings.with(&patch);
        if !self.loaded || next == self.settings {
            return None;
        }
        if self.saving {
            self.pending = true;
            return None;
        }
        self.error = None;
        self.saving = true;
        let before = self.settings.clone();
        self.show_settings(next);
        Some(Save { patch, before })
    }

    /// The save's answer: the stored settings, or the refusal (the value
    /// goes back). True when a field was left while it ran, so its save
    /// comes next.
    pub fn saved(&mut self, save: &Save, answer: Result<WordsSettings, CommandError>) -> bool {
        self.saving = false;
        match answer {
            Ok(stored) => self.show_settings(stored),
            Err(error) => {
                self.show_settings(save.before.clone());
                self.error = Some(error_text(&error));
            }
        }
        std::mem::take(&mut self.pending)
    }

    /// The hint as typed was left: its save, if it changed.
    pub fn leave_vocabulary(&mut self) -> Option<Save> {
        if self.vocabulary == self.settings.vocabulary {
            return None;
        }
        self.save(Patch::Vocabulary(self.vocabulary.clone()))
    }

    /// "Write it as a sentence".
    pub fn as_sentence(&mut self) -> Option<Save> {
        let sentence = hint_as_sentence(&self.vocabulary);
        self.save_vocabulary(sentence)
    }

    /// "Keep what fits".
    pub fn keep_what_fits(&mut self) -> Option<Save> {
        let kept = trim_hint_to_chars(&self.vocabulary, HINT_CHAR_LIMIT);
        self.save_vocabulary(kept)
    }

    fn save_vocabulary(&mut self, text: String) -> Option<Save> {
        let save = self.save(Patch::Vocabulary(text.clone()));
        if save.is_some() {
            self.vocabulary = text;
        }
        save
    }

    /// The filler words field was left: its save, if the list changed.
    pub fn leave_filler_words(&mut self) -> Option<Save> {
        if self.filler_words == filler_text(&self.settings.filler_words) {
            return None;
        }
        // The same list written another way saves nothing and stays as
        // typed, as today's.
        self.save(Patch::FillerWords(parse_filler_words(&self.filler_words)))
    }

    /// The pause field was typed in: its digits.
    pub fn type_pause(&mut self, text: &str) {
        self.pause = digits(text);
    }

    /// The pause field was left or Enter pressed (`commit`).
    pub fn commit_pause(&mut self) -> Option<Save> {
        match pause_of(&self.pause) {
            None => {
                self.pause = self.settings.pause_ms.to_string();
                None
            }
            Some(ms) => {
                self.pause = ms.to_string();
                if ms == self.settings.pause_ms {
                    None
                } else {
                    let save = self.save(Patch::Pause(ms));
                    // Refused only because a save is running: it follows.
                    self.pause_waiting = save.is_none() && self.saving;
                    save
                }
            }
        }
    }

    /// After a save: the pause committed while it ran, if it still differs.
    pub fn waiting_pause(&mut self) -> Option<Save> {
        if !std::mem::take(&mut self.pause_waiting) {
            return None;
        }
        self.commit_pause()
    }

    /// Everything typed and not saved yet, for when the page closes (today's
    /// fields save on unmount).
    pub fn unsaved(&self) -> Vec<Patch> {
        let mut out = Vec::new();
        if self.loaded && self.vocabulary != self.settings.vocabulary {
            out.push(Patch::Vocabulary(self.vocabulary.clone()));
        }
        if self.loaded && self.filler_words != filler_text(&self.settings.filler_words) {
            let words = parse_filler_words(&self.filler_words);
            if words != self.settings.filler_words {
                out.push(Patch::FillerWords(words));
            }
        }
        if let Some(ms) =
            pause_of(&self.pause).filter(|ms| self.loaded && *ms != self.settings.pause_ms)
        {
            out.push(Patch::Pause(ms));
        }
        out
    }

    // ---- replacements ----

    fn rows(&self) -> &[TextReplacement] {
        self.info.as_ref().map_or(&[], |info| &info.rows)
    }

    /// The rows Find leaves: those whose heard or written phrase holds the
    /// query, case ignored.
    pub fn shown(&self) -> Vec<TextReplacement> {
        let needle = self.query.trim().to_lowercase();
        self.rows()
            .iter()
            .filter(|row| {
                needle.is_empty()
                    || row.from.to_lowercase().contains(&needle)
                    || row.to.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect()
    }

    /// The pasted list and what of it is new.
    pub fn parsed(&self) -> Option<(Parsed, Vec<TextReplacement>)> {
        let text = self.importing.as_ref()?;
        let parsed = parse_replacement_lines(text);
        let fresh = missing_from(self.rows(), &parsed.pairs);
        Some((parsed, fresh))
    }

    /// Add (the form): the one replacement to add, or `None` when a phrase
    /// is empty or an add is running.
    pub fn add_one(&mut self) -> Option<Vec<TextReplacement>> {
        let (from, to) = (self.heard.trim(), self.written.trim());
        if self.busy || from.is_empty() || to.is_empty() {
            return None;
        }
        let row = TextReplacement {
            from: from.to_string(),
            to: to.to_string(),
        };
        self.start_add();
        Some(vec![row])
    }

    /// "Add n" under the paste box: the new entries.
    pub fn add_pasted(&mut self) -> Option<Vec<TextReplacement>> {
        let (_, fresh) = self.parsed()?;
        if self.busy || fresh.is_empty() {
            return None;
        }
        self.start_add();
        Some(fresh)
    }

    fn start_add(&mut self) {
        self.busy = true;
        self.replacements_error = None;
        self.suggestions.forget_said();
    }

    /// An add's answer. `pasted` says which form asked: the form empties its
    /// fields, the paste box closes, each only when the add worked.
    pub fn added(&mut self, pasted: bool, answer: Result<AddReport, CommandError>) {
        self.busy = false;
        match answer {
            Ok(report) => {
                self.notice = Some(if report.duplicates > 0 {
                    format!(
                        "Added {}; {} you already had.",
                        report.added, report.duplicates
                    )
                } else {
                    format!("Added {}.", report.added)
                });
                self.info = Some(report.info);
                if pasted {
                    self.importing = None;
                } else {
                    self.heard.clear();
                    self.written.clear();
                }
            }
            Err(error) => self.replacements_error = Some(error_text(&error)),
        }
    }

    /// A remove starts: the error line goes.
    pub fn start_remove(&mut self) {
        self.replacements_error = None;
        self.suggestions.forget_said();
    }

    /// A remove's answer, or the error of any other replacements command.
    pub fn replacements_answer(&mut self, answer: Result<ReplacementsInfo, CommandError>) {
        match answer {
            Ok(info) => {
                self.info = Some(info);
                if std::mem::take(&mut self.unread) {
                    self.replacements_error = None;
                }
            }
            Err(error) => {
                self.unread = error.code == replacements_file::READ_FAILED;
                self.replacements_error = Some(error_text(&error));
            }
        }
    }

    // ---- what the page shows ----

    pub fn view(&self) -> WordsView {
        let length = hint_length(&self.vocabulary);
        let over = length > HINT_CHAR_LIMIT;
        let parakeet = self.settings.parakeet;
        let has_draft = !self.vocabulary.trim().is_empty();
        let rows = self.rows();
        let shown = self.shown();
        let parsed = self.parsed();
        let pause_ms = self.pause.parse::<u64>().unwrap_or(0);
        let skipped = self
            .info
            .as_ref()
            .map_or(&[][..], |info| &info.skipped_lines[..]);
        WordsView {
            parakeet,
            vocabulary: self.vocabulary.clone(),
            counter: format!("{length} / {HINT_CHAR_LIMIT}"),
            counter_tip: format!("Whisper reads about {HINT_CHAR_LIMIT} characters of custom words"),
            over,
            over_text: (!parakeet && over).then(|| {
                format!(
                    "Over by {} characters. Whisper won't see the end. Move words it keeps getting wrong to Replacements.",
                    length - HINT_CHAR_LIMIT
                )
            }),
            hint_buttons: !parakeet && has_draft,
            offer_sentence: !parakeet && has_draft && offers_sentence(&self.vocabulary),
            offer_keep: !parakeet && has_draft && over,

            filler_on: self.settings.filler_on,
            filler_words: self.filler_words.clone(),
            pause: self.pause.clone(),
            pause_readable: format!("\u{2248} {}", readable_ms(pause_ms)),
            more: self.more.clone(),
            advanced: self.advanced,
            saving: self.saving,
            // The Suggestions card may not be there to say that it could not
            // be read, so this line says it; its Refresh reads it again.
            error: self
                .error
                .clone()
                .or_else(|| self.suggestions.unread().cloned()),

            count: match &self.info {
                Some(info) => info.rows.len().to_string(),
                None => "...".into(),
            },
            noun: if rows.len() == 1 {
                "replacement"
            } else {
                "replacements"
            },
            path: self
                .info
                .as_ref()
                .map(|info| info.path.clone())
                .unwrap_or_default(),
            can_copy: !rows.is_empty(),
            copied: self.copied.is_some(),
            skipped: (!skipped.is_empty()).then(|| {
                format!(
                    "{} {} skipped: {}. Each needs \"heard -> written\".",
                    skipped.len(),
                    if skipped.len() == 1 { "line" } else { "lines" },
                    skipped
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }),
            heard: self.heard.clone(),
            written: self.written.clone(),
            can_add: !self.busy && !self.heard.trim().is_empty() && !self.written.trim().is_empty(),
            query: self.query.clone(),
            empty: match (&self.info, shown.is_empty()) {
                (Some(_), true) if !self.query.trim().is_empty() => Some("No match."),
                (Some(_), true) => Some("None yet."),
                _ => None,
            },
            rows: shown,
            importing: self.importing.clone(),
            preview: parsed.as_ref().and_then(|(parsed, fresh)| {
                let text = self.importing.as_deref().unwrap_or_default();
                if text.trim().is_empty() {
                    return None;
                }
                let already = parsed.pairs.len() - fresh.len();
                let mut summary = format!("{} new", fresh.len());
                if already > 0 {
                    summary.push_str(&format!(", {already} already there"));
                }
                if !parsed.errors.is_empty() {
                    summary.push_str(&format!(", {} not understood", parsed.errors.len()));
                }
                Some(Preview {
                    rows: fresh
                        .iter()
                        .take(PREVIEW_ROWS)
                        .map(|row| format!("{} \u{2192} {}", row.from, row.to))
                        .collect(),
                    summary,
                    errors: parsed
                        .errors
                        .iter()
                        .take(PREVIEW_ERRORS)
                        .map(|(line, text)| {
                            format!("Line {line}: \"{text}\" needs \"heard -> written\".")
                        })
                        .collect(),
                })
            }),
            add_pasted: match &parsed {
                Some((_, fresh)) if !fresh.is_empty() => format!("Add {}", fresh.len()),
                _ => "Add ".into(),
            },
            can_add_pasted: !self.busy && parsed.as_ref().is_some_and(|(_, f)| !f.is_empty()),
            notice: self.notice.clone(),
            replacements_error: self.replacements_error.clone(),
            format_open: self.format_open,
            suggestions: self.suggestions.view(),
        }
    }
}

/// The pasted list's preview (`.replacement-preview`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// "heard → written", the first 50 new ones.
    pub rows: Vec<String>,
    /// "3 new, 1 already there, 1 not understood".
    pub summary: String,
    /// "Line 4: "x" needs "heard -> written".", the first five.
    pub errors: Vec<String>,
}

/// Everything the page draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordsView {
    pub parakeet: bool,
    pub vocabulary: String,
    /// "56 / 450".
    pub counter: String,
    pub counter_tip: String,
    pub over: bool,
    pub over_text: Option<String>,
    /// The row of the hint's buttons is there (empty or not).
    pub hint_buttons: bool,
    pub offer_sentence: bool,
    pub offer_keep: bool,

    pub filler_on: bool,
    pub filler_words: String,
    pub pause: String,
    /// "≈ 0.3 s".
    pub pause_readable: String,
    pub more: Vec<More>,
    pub advanced: bool,
    pub saving: bool,
    pub error: Option<String>,

    /// "6", or "..." before the first answer.
    pub count: String,
    pub noun: &'static str,
    pub path: String,
    pub can_copy: bool,
    pub copied: bool,
    pub skipped: Option<String>,
    pub heard: String,
    pub written: String,
    pub can_add: bool,
    pub query: String,
    pub rows: Vec<TextReplacement>,
    /// "None yet." or "No match." in the list.
    pub empty: Option<&'static str>,
    pub importing: Option<String>,
    pub preview: Option<Preview>,
    /// "Add 3", or "Add " with nothing new.
    pub add_pasted: String,
    pub can_add_pasted: bool,
    pub notice: Option<String>,
    pub replacements_error: Option<String>,
    pub format_open: bool,
    pub suggestions: SuggestionsView,
}
