//! Suggested replacements: what an assistant proposes and what the user
//! fixes in History, until each is a line of `replacements.txt` or is turned
//! down (`docs/ASSISTANT-ACCESS.md`, section 6).
//!
//! `replacements.txt` stays the only list a dictation uses. The table here
//! only says who proposed a pair and what the user decided. So the file is
//! always written before the table: after a crash between the two, a waiting
//! suggestion whose rule is there is marked approved by the next [`list`].
//!
//! No function here holds the database while it reads the file or compares
//! texts, so a dictation never waits for that. They take a moment, though:
//! call them off the interface's thread.

use std::cell::OnceCell;
use std::collections::HashSet;

use chrono::{DateTime, Utc};
use rusqlite::{params, types::ToSql, OptionalExtension, Row};
use uuid::Uuid;

use super::store::{Assistant, KEPT_FOR};
use crate::{
    core::Core,
    db::{optional_date, Database},
    error::CommandError,
    events::CoreEvent,
    replacements_file::{
        heard_key, notify_backup, reads_back, replacements_error, with_row, ReplacementsInfo,
    },
    text_replace::{apply, TextReplacement},
    transcript::Transcript,
};

/// The longest heard phrase and the longest text for it, in characters.
pub(super) const MAX_HEARD: usize = 100;
pub(super) const MAX_WRITTEN: usize = 200;
/// How many suggestions of one assistant can wait.
const MAX_WAITING: u32 = 100;
/// How many dictations a replay looks at.
const REPLAYED: u32 = 500;
/// From this part of them on, a rule is said to change many.
const MANY_PERCENT: u32 = 5;
const MAX_EXAMPLES: usize = 5;
/// A rule that was put back this often is turned off.
const UNDOS_UNTIL_OFF: u32 = 2;

/// One pair of what Scribe hears and what it should write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub id: String,
    pub heard: String,
    pub written: String,
    /// Why, in the assistant's words. None for the user's own fix.
    pub reason: Option<String>,
    pub source: SuggestionSource,
    /// The entries it was seen in, as far as they still exist.
    pub transcript_ids: Vec<String>,
    pub state: SuggestionState,
    /// How often the user put its words back.
    pub undos: u32,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionSource {
    /// Its name is there for as long as the suggestion is listed, also when
    /// it is disconnected.
    Assistant {
        id: String,
        name: String,
    },
    You,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionState {
    Waiting,
    Approved,
    TurnedDown,
    /// Approved once, and off since its words were put back twice.
    Off,
}

impl SuggestionState {
    /// The name in the database.
    fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Approved => "approved",
            Self::TurnedDown => "turned_down",
            Self::Off => "off",
        }
    }

    /// One this version doesn't know reads as turned down: it is no rule, and
    /// it doesn't come back.
    fn from_name(name: &str) -> Self {
        [Self::Waiting, Self::Approved, Self::Off]
            .into_iter()
            .find(|state| state.name() == name)
            .unwrap_or(Self::TurnedDown)
    }
}

/// What the Words card shows ([`list`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    /// Newest first, and those of one call in its order.
    pub waiting: Vec<Waiting>,
    /// What was decided in the last 30 days, newest first and only the last
    /// decision for each heard phrase.
    pub decided: Vec<Decided>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub suggestion: Suggestion,
    pub preview: Preview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decided {
    pub suggestion: Suggestion,
    /// Whether `replacements.txt` has it now. The user can also have removed
    /// or changed an approved one there.
    pub is_rule: bool,
}

/// What a pair would do as a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// It is one already, so there is nothing to ask.
    pub is_rule: bool,
    pub warnings: Vec<Warning>,
    pub replay: Replay,
}

/// What to know before approving a pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    Email,
    Link,
    Number,
    ChangesRule { heard: String, old: String },
    Chain { result: String },
    ManyEntries { changed: u32, of: u32 },
}

impl Warning {
    /// The sentence to show.
    pub fn text(&self) -> String {
        match self {
            Self::Email => "Writes an email address.".into(),
            Self::Link => "Writes a link.".into(),
            Self::Number => "Contains a number.".into(),
            Self::ChangesRule { heard, old } => {
                format!("Changes your rule: {heard} is now written as {old}.")
            }
            Self::Chain { result } => {
                format!("Another rule would change this again, to {result}.")
            }
            Self::ManyEntries { changed, of } => format!(
                "Would have changed {changed} of your last {of} dictations. \
                 Check that people don't say this normally."
            ),
        }
    }
}

/// How many of the last dictations a rule would have changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replay {
    pub changed: u32,
    /// Up to 500, or as many as there are.
    pub of: u32,
    /// The newest few of those it would have changed.
    pub examples: Vec<Example>,
}

/// The place of the first change in a dictation, as one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub transcript_id: String,
    pub created_at: DateTime<Utc>,
    /// With today's rules, and with the new one too.
    pub before: String,
    pub after: String,
}

/// What [`approve`] and [`every_time`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// How many replacements became a rule.
    pub added: u32,
    /// What `replacements.txt` holds now.
    pub rules: ReplacementsInfo,
}

/// Words in an entry's text, to change just these. If the entry doesn't have
/// them there any more, nothing is changed (`entry_changed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// In bytes, as Rust and Slint count.
    pub start: usize,
    pub text: String,
}

/// An approved rule that can have written the words at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenBy {
    pub suggestion_id: String,
    pub heard: String,
    pub written: String,
    pub place: Place,
}

/// What [`put_back`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct PutBack {
    pub transcript: Transcript,
    /// This was the second time, so the rule was removed. [`approve`] turns
    /// it back on.
    pub rule_is_off: bool,
}

// For the Words card.

/// What waits, with its warnings, and what was decided in the last 30 days.
pub fn list(core: &Core, now: DateTime<Utc>) -> Result<Review, CommandError> {
    let rules = core.replacements().current().rows;
    let (mut review, dictations, settled) = {
        let db = core.backend().db()?;
        let settled = db.approve_what_is_a_rule(&rules, now)?;
        let mut waiting = db.suggestions("state = 'waiting'", &[])?;
        let mut decided = db.suggestions(
            "state <> 'waiting' AND decided_at >= ?1",
            &[&(now - KEPT_FOR).to_rfc3339()],
        )?;
        for suggestion in waiting.iter_mut().chain(&mut decided) {
            db.keep_existing(&mut suggestion.transcript_ids)?;
        }
        let dictations = if waiting.is_empty() {
            Vec::new()
        } else {
            db.last_dictations()?
        };
        (Review::of(waiting, decided, &rules), dictations, settled)
    };
    if settled > 0 {
        tell(core);
    }
    let past = Past::new(rules, dictations);
    for waiting in &mut review.waiting {
        waiting.preview = past.preview(&waiting.suggestion.rule());
    }
    Ok(review)
}

/// Makes rules of these suggestions, each in one write. A rule there is for
/// the same phrase is changed. It also turns a rule back on that was turned
/// off, and takes one that was turned down after all.
///
/// After an error those before it are rules; [`list`] says which.
pub fn approve(core: &Core, ids: &[String], now: DateTime<Utc>) -> Result<Approval, CommandError> {
    let chosen = {
        let db = core.backend().db()?;
        let chosen = ids.iter().map(|id| db.suggestion(id));
        chosen.collect::<Result<Vec<_>, _>>()?
    };
    let mut rules = core.replacements().current();
    let mut added = 0;
    let mut result = Ok(());
    for suggestion in &chosen {
        if suggestion.state == SuggestionState::Approved && is_rule(&rules.rows, &suggestion.rule())
        {
            continue;
        }
        let approved = write_rule(core, &suggestion.rule()).and_then(|info| {
            rules = info;
            added += 1;
            core.backend().db()?.suggestion_approved(suggestion, now)
        });
        if approved.is_err() {
            result = approved;
            break;
        }
    }
    if added > 0 {
        tell(core);
    }
    result.map(|()| Approval { added, rules })
}

/// Turns these suggestions down: no assistant's brings the same pair back.
/// One that no longer waits stays as it was decided.
pub fn turn_down(core: &Core, ids: &[String], now: DateTime<Utc>) -> Result<(), CommandError> {
    {
        let db = core.backend().db()?;
        for id in ids {
            db.change_suggestions(
                "state = 'turned_down', decided_at = ?2",
                "id = ?1 AND state = 'waiting'",
                params![id, now.to_rfc3339()],
            )?;
        }
    }
    tell(core);
    Ok(())
}

// For a word in History.

/// Writes `written` in place of the words the user chose, in this entry
/// only. The rest of the dictations is [`preview`]'s and [`every_time`]'s.
pub fn fix(
    core: &Core,
    transcript_id: &str,
    place: &Place,
    written: &str,
) -> Result<Transcript, CommandError> {
    let written = written.trim();
    if written.is_empty() {
        return Err(CommandError::new("empty_fix", "Type what this should say."));
    }
    let fixed = core
        .backend()
        .db()?
        .change_words(transcript_id, place, written)?;
    crate::voice_files::text_changed(core.backend().dirs(), &fixed);
    notify_backup(core);
    Ok(fixed)
}

/// What writing `written` every time would do. An error
/// (`not_a_replacement`) when the pair can't be a rule: then don't ask.
pub fn preview(core: &Core, heard: &str, written: &str) -> Result<Preview, CommandError> {
    let rule = own_rule(heard, written)?;
    let rules = core.replacements().current().rows;
    let dictations = core.backend().db()?.last_dictations()?;
    Ok(Past::new(rules, dictations).preview(&rule))
}

/// "Every time": the user's own fix becomes a rule at once. What waits for
/// the same phrase is settled with it, so the word is listed once.
pub fn every_time(
    core: &Core,
    transcript_id: &str,
    heard: &str,
    written: &str,
    now: DateTime<Utc>,
) -> Result<Approval, CommandError> {
    let rule = own_rule(heard, written)?;
    let added = u32::from(!is_rule(&core.replacements().current().rows, &rule));
    let rules = write_rule(core, &rule)?;
    core.backend().db()?.own_fix(&rule, transcript_id, now)?;
    tell(core);
    Ok(Approval { added, rules })
}

/// The approved rules that can have written the words at `at`, a position in
/// the entry's text in bytes: the longest words first, then the newest rule.
/// Scribe doesn't keep which rule changed what, so two rules that write the
/// same are both here. Empty for a word no rule wrote.
pub fn written_by(
    core: &Core,
    transcript_id: &str,
    at: usize,
) -> Result<Vec<WrittenBy>, CommandError> {
    let rules = core.replacements().current().rows;
    let (entry, approved) = {
        let db = core.backend().db()?;
        let entry = db.get_transcript_by_id(transcript_id)?;
        let approved = db.suggestions("state = 'approved'", &[])?;
        (entry.ok_or_else(entry_changed)?, approved)
    };
    let mut found: Vec<WrittenBy> = approved
        .into_iter()
        // A rule can't have changed a text that was ready before it.
        .filter(|rule| rule.decided_at.is_some_and(|at| at <= entry.created_at))
        .filter(|rule| is_rule(&rules, &rule.rule()))
        .filter_map(|rule| {
            // Another rule can have changed its words again.
            let words = apply(&rule.heard, &rules);
            let start = words_at(&entry.text, &words, at)?;
            Some(WrittenBy {
                suggestion_id: rule.id,
                heard: rule.heard,
                written: rule.written,
                place: Place { start, text: words },
            })
        })
        .collect();
    found.sort_by_key(|rule| std::cmp::Reverse(rule.place.text.len()));
    Ok(found)
}

/// Puts back what was heard, in this entry only. The second time for one
/// rule turns it off.
pub fn put_back(
    core: &Core,
    transcript_id: &str,
    word: &WrittenBy,
    now: DateTime<Utc>,
) -> Result<PutBack, CommandError> {
    let suggestion = {
        let db = core.backend().db()?;
        let entry = db.get_transcript_by_id(transcript_id)?;
        let entry = entry.ok_or_else(entry_changed)?;
        // Before the rule goes.
        with_words(&entry.text, &word.place, &word.heard)?;
        db.suggestion(&word.suggestion_id)?
    };
    let counts = suggestion.state == SuggestionState::Approved;
    let rule_is_off = counts && suggestion.undos + 1 >= UNDOS_UNTIL_OFF;
    if rule_is_off {
        remove_rule(core, &suggestion.rule())?;
    }
    let transcript = {
        let db = core.backend().db()?;
        let changed = db.change_words(transcript_id, &word.place, &word.heard);
        // An entry that changed in the meantime is not an undo, but a rule
        // that is gone is off.
        if rule_is_off {
            db.change_suggestions(
                "undos = undos + 1, state = 'off', decided_at = ?2",
                "id = ?1",
                params![suggestion.id, now.to_rfc3339()],
            )?;
        } else if counts && changed.is_ok() {
            db.change_suggestions("undos = undos + 1", "id = ?1", params![suggestion.id])?;
        }
        changed
    };
    if rule_is_off {
        tell(core);
    }
    let transcript = transcript?;
    crate::voice_files::text_changed(core.backend().dirs(), &transcript);
    notify_backup(core);
    Ok(PutBack {
        transcript,
        rule_is_off,
    })
}

// What these share.

/// Tells the interface that the list changed.
fn tell(core: &Core) {
    let waiting = core
        .backend()
        .db()
        .and_then(|db| db.waiting_suggestions(None));
    match waiting {
        Ok(waiting) => core.emit(CoreEvent::SuggestionsChanged { waiting }),
        Err(error) => log::warn!("Could not count the suggestions: {}", error.message),
    }
}

fn write_rule(core: &Core, rule: &TextReplacement) -> Result<ReplacementsInfo, CommandError> {
    let info = core.replacements().put(rule).map_err(replacements_error)?;
    notify_backup(core);
    Ok(info)
}

fn remove_rule(core: &Core, rule: &TextReplacement) -> Result<(), CommandError> {
    let replacements = core.replacements();
    let mut rows = replacements.current().rows;
    // The user can have the same line twice.
    while is_rule(&rows, rule) {
        let left = replacements.remove(rule).map_err(replacements_error)?.rows;
        if left.len() == rows.len() {
            break;
        }
        rows = left;
    }
    notify_backup(core);
    Ok(())
}

/// Whether `rules` write this phrase like this. The first line with a phrase
/// is its rule.
fn is_rule(rules: &[TextReplacement], rule: &TextReplacement) -> bool {
    rule_for(rules, &rule.from).is_some_and(|have| have.to == rule.to)
}

fn rule_for<'a>(rules: &'a [TextReplacement], heard: &str) -> Option<&'a TextReplacement> {
    let key = heard_key(heard);
    rules.iter().find(|have| heard_key(&have.from) == key)
}

/// The pair as a line of `replacements.txt`, or why it can't be one.
fn rule(heard: &str, written: &str) -> Result<TextReplacement, &'static str> {
    let rule = TextReplacement {
        from: heard.trim().to_string(),
        to: written.trim().to_string(),
    };
    let either = |wrong: fn(char) -> bool| rule.from.contains(wrong) || rule.to.contains(wrong);
    if either(is_hidden) {
        return Err(HIDDEN);
    }
    if !rule.from.contains(char::is_alphanumeric) {
        return Err("What was heard needs a letter or a digit.");
    }
    if rule.to.is_empty() {
        return Err("What to write is empty.");
    }
    if rule.from == rule.to {
        return Err("Both texts are the same.");
    }
    if rule.from.chars().count() > MAX_HEARD || rule.to.chars().count() > MAX_WRITTEN {
        return Err("The limit is 100 characters for what was heard and 200 for what to write.");
    }
    if !reads_back(&rule) {
        return Err(
            "What was heard can't begin with # or have an arrow like ->, and neither \
             text can begin or end with a quotation mark.",
        );
    }
    Ok(rule)
}

const HIDDEN: &str = "It has a line break or a character that can't be seen.";

fn own_rule(heard: &str, written: &str) -> Result<TextReplacement, CommandError> {
    rule(heard, written).map_err(|why| CommandError::new("not_a_replacement", why))
}

/// A character that would make the user approve something else than what is
/// shown: a break, a mark that turns the direction of the text, or one
/// without a width. The two joiners are not among them, because Persian,
/// Hindi and emoji are written with them.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

fn entry_changed() -> CommandError {
    CommandError::new(
        "entry_changed",
        "This entry has changed. Choose the word again.",
    )
}

/// `text` with `new` where `place` has its words.
fn with_words(text: &str, place: &Place, new: &str) -> Result<String, CommandError> {
    let end = place.start.saturating_add(place.text.len());
    if place.text.is_empty() || text.get(place.start..end) != Some(place.text.as_str()) {
        return Err(entry_changed());
    }
    Ok(format!("{}{new}{}", &text[..place.start], &text[end..]))
}

/// Where `words` begin, as whole words around the byte `at`.
fn words_at(text: &str, words: &str, at: usize) -> Option<usize> {
    let is_end = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    text.match_indices(words)
        .map(|(start, _)| (start, start + words.len()))
        .filter(|(start, end)| (*start..*end).contains(&at))
        .find(|(start, end)| {
            is_end(text[..*start].chars().next_back()) && is_end(text[*end..].chars().next())
        })
        .map(|(start, _)| start)
}

impl Suggestion {
    fn rule(&self) -> TextReplacement {
        TextReplacement {
            from: self.heard.clone(),
            to: self.written.clone(),
        }
    }

    fn is_from(&self, assistant: &Assistant) -> bool {
        matches!(&self.source, SuggestionSource::Assistant { id, .. } if *id == assistant.id)
    }
}

impl Review {
    fn of(
        waiting: Vec<Suggestion>,
        mut decided: Vec<Suggestion>,
        rules: &[TextReplacement],
    ) -> Self {
        // An approved one is before those that were settled with it.
        decided.sort_by_key(|one| {
            std::cmp::Reverse((one.decided_at, one.state == SuggestionState::Approved))
        });
        let mut phrases = HashSet::new();
        decided.retain(|suggestion| phrases.insert(heard_key(&suggestion.heard)));
        Self {
            waiting: waiting
                .into_iter()
                .map(|suggestion| Waiting {
                    suggestion,
                    preview: Preview {
                        is_rule: false,
                        warnings: Vec::new(),
                        replay: Replay::default(),
                    },
                })
                .collect(),
            decided: decided
                .into_iter()
                .map(|suggestion| Decided {
                    is_rule: is_rule(rules, &suggestion.rule()),
                    suggestion,
                })
                .collect(),
        }
    }
}

// The replay.

struct Dictation {
    id: String,
    created_at: DateTime<Utc>,
    text: String,
}

/// The last dictations, to see what a new rule would have done to them. It
/// compares what today's rules make of each text with what they make of it
/// together with the new one, by the function a dictation uses.
///
/// A text was saved after the rules of its day, and Scribe doesn't keep the
/// words before them. So the count is a little low, and for a phrase that has
/// a rule already it is about 0.
struct Past {
    rules: Vec<TextReplacement>,
    /// The words the rules write.
    of_rules: HashSet<String>,
    dictations: Vec<PastDictation>,
}

struct PastDictation {
    dictation: Dictation,
    words: HashSet<String>,
    /// With today's rules.
    now: OnceCell<String>,
}

impl Past {
    fn new(rules: Vec<TextReplacement>, dictations: Vec<Dictation>) -> Self {
        Self {
            of_rules: rules.iter().flat_map(|rule| words_of(&rule.to)).collect(),
            rules,
            dictations: dictations
                .into_iter()
                .map(|dictation| PastDictation {
                    words: words_of(&dictation.text).collect(),
                    dictation,
                    now: OnceCell::new(),
                })
                .collect(),
        }
    }

    fn preview(&self, rule: &TextReplacement) -> Preview {
        let replay = self.replay(rule);
        Preview {
            is_rule: is_rule(&self.rules, rule),
            warnings: self.warnings(rule, &replay),
            replay,
        }
    }

    fn replay(&self, rule: &TextReplacement) -> Replay {
        let with_it = with_row(&self.rules, rule);
        let mut replay = Replay {
            of: self.dictations.len() as u32,
            ..Replay::default()
        };
        // Rules match whole words, so a text without the phrase's first word
        // can't change, unless another rule writes that word. This leaves out
        // nearly all of them.
        let first = words_of(&rule.from).next().unwrap_or_default();
        let in_a_rule = self.of_rules.contains(&first);
        for past in &self.dictations {
            if !in_a_rule && !past.words.contains(&first) {
                continue;
            }
            let text = &past.dictation.text;
            let before = past.now.get_or_init(|| apply(text, &self.rules));
            let after = apply(text, &with_it);
            if *before == after {
                continue;
            }
            replay.changed += 1;
            if replay.examples.len() < MAX_EXAMPLES {
                let (before, after) = first_change(before, &after);
                replay.examples.push(Example {
                    transcript_id: past.dictation.id.clone(),
                    created_at: past.dictation.created_at,
                    before,
                    after,
                });
            }
        }
        replay
    }

    fn warnings(&self, rule: &TextReplacement, replay: &Replay) -> Vec<Warning> {
        let mut warnings = Vec::new();
        if has_email(&rule.to) {
            warnings.push(Warning::Email);
        }
        if has_link(&rule.to) {
            warnings.push(Warning::Link);
        }
        if words_of(&rule.to).any(|word| word.chars().all(char::is_numeric)) {
            warnings.push(Warning::Number);
        }
        if let Some(old) = rule_for(&self.rules, &rule.from).filter(|old| old.to != rule.to) {
            warnings.push(Warning::ChangesRule {
                heard: old.from.clone(),
                old: old.to.clone(),
            });
        }
        let result = apply(&rule.from, &with_row(&self.rules, rule));
        if result != rule.to {
            warnings.push(Warning::Chain { result });
        }
        let Replay { changed, of, .. } = *replay;
        if changed > 0 && changed * 100 >= of * MANY_PERCENT {
            warnings.push(Warning::ManyEntries { changed, of });
        }
        warnings
    }
}

/// The runs of letters and digits in `text`, in lower case char by char, as
/// `text_replace` compares.
fn words_of(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.chars().flat_map(char::to_lowercase).collect())
}

fn has_email(text: &str) -> bool {
    text.split_whitespace().any(is_email)
}

fn is_email(word: &str) -> bool {
    word.split_once('@').is_some_and(|(name, host)| {
        name.ends_with(char::is_alphanumeric) && host.starts_with(char::is_alphanumeric)
    })
}

/// Endings of web addresses that are not also those of files and libraries,
/// so "Next.js" and "CLAUDE.md" are no links.
const LINK_ENDINGS: [&str; 24] = [
    "ai", "app", "biz", "co", "com", "de", "dev", "edu", "eu", "gov", "info", "io", "link", "me",
    "net", "online", "org", "ru", "shop", "site", "uk", "us", "xyz", "zip",
];

fn has_link(text: &str) -> bool {
    text.split_whitespace()
        .filter(|word| !is_email(word))
        .any(|word| {
            let word = word.to_lowercase();
            let host = word.split(['/', '?', '#', ':']).next().unwrap_or_default();
            let host = host.trim_matches(|c: char| !c.is_alphanumeric());
            word.contains("://")
                || host.starts_with("www.")
                || host
                    .rsplit_once('.')
                    .is_some_and(|(name, end)| !name.is_empty() && LINK_ENDINGS.contains(&end))
        })
}

/// Both texts around the first place where they differ.
fn first_change(before: &str, after: &str) -> (String, String) {
    let [before, after]: [Vec<char>; 2] = [before, after].map(|text| text.chars().collect());
    let same = before.iter().zip(&after).take_while(|(a, b)| a == b);
    let at = same.count();
    (around(&before, at), around(&after, at))
}

/// Some words before and after `at`, on one line, with dots where the text
/// goes on.
fn around(text: &[char], at: usize) -> String {
    const BEFORE: usize = 40;
    const AFTER: usize = 60;
    let is_space = |index: &usize| text[*index].is_whitespace();
    let start = match at.saturating_sub(BEFORE) {
        0 => 0,
        cut => (cut..at).find(is_space).map_or(cut, |space| space + 1),
    };
    let end = match at + AFTER {
        cut if cut >= text.len() => text.len(),
        cut => (at + 1..cut).rev().find(is_space).unwrap_or(cut),
    };
    let line = text[start..end]
        .iter()
        .map(|c| if c.is_whitespace() { ' ' } else { *c });
    let dots = |cut: bool| if cut { "..." } else { "" };
    format!(
        "{}{}{}",
        dots(start > 0),
        line.collect::<String>(),
        dots(end < text.len())
    )
}

// What an assistant proposes.

pub(super) struct Proposal<'a> {
    pub heard: &'a str,
    pub written: &'a str,
    pub reason: &'a str,
    /// Entries this assistant may read.
    pub transcript_ids: Vec<&'a str>,
}

/// What an assistant is told of its proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The user has a suggestion for this phrase.
    Waiting,
    AlreadyWaiting,
    AlreadyARule,
    TurnedDown,
    Refused(&'static str),
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::AlreadyWaiting => "already_waiting",
            Self::AlreadyARule => "already_a_rule",
            Self::TurnedDown => "turned_down",
            Self::Refused(_) => "refused",
        }
    }
}

const FULL: &str =
    "100 of your suggestions already wait for the user, who has to decide on some of them first.";

impl Database {
    /// Lets the user decide on `proposal`, unless it was decided already.
    /// Also answers whether it is new to the user.
    ///
    /// What others proposed can come from entries this assistant may not
    /// read, so it is only told of them when `sees_all`. Else the answer to
    /// what they stand in the way of is `Waiting`, as if they were not there,
    /// and so is the answer to its own that waits: two different ones would
    /// tell the two cases apart.
    pub(super) fn propose(
        &self,
        assistant: &Assistant,
        sees_all: bool,
        proposal: &Proposal<'_>,
        rules: &[TextReplacement],
        now: DateTime<Utc>,
    ) -> Result<(Outcome, bool), CommandError> {
        let told = |outcome| Ok((outcome, false));
        let rule = match rule(proposal.heard, proposal.written) {
            Ok(rule) => rule,
            Err(why) => return told(Outcome::Refused(why)),
        };
        if proposal.reason.contains(is_hidden) {
            return told(Outcome::Refused(HIDDEN));
        }
        // It can read the rules anyway.
        if is_rule(rules, &rule) {
            return told(Outcome::AlreadyARule);
        }
        let key = heard_key(&rule.from);
        let known = self.suggestions("heard_key = ?1", &[&key])?;
        let waits = |one: &Suggestion| one.state == SuggestionState::Waiting;
        // Approved and no longer a rule: the user removed it.
        let decided = |one: &Suggestion| one.written == rule.to && !waits(one);

        let mut own = known
            .iter()
            .filter(|one| sees_all || one.is_from(assistant));
        if own.clone().any(decided) {
            return told(Outcome::TurnedDown);
        }
        if own.any(waits) {
            return told(if sees_all {
                Outcome::AlreadyWaiting
            } else {
                Outcome::Waiting
            });
        }
        // Before the others are looked at, or the answer would tell of them.
        if self.waiting_suggestions(Some(&assistant.id))? >= MAX_WAITING {
            return told(Outcome::Refused(FULL));
        }
        if known.iter().any(|one| waits(one) || decided(one)) {
            return told(Outcome::Waiting);
        }
        self.add_suggestion(
            &rule,
            Some((assistant, proposal.reason.trim())),
            &proposal.transcript_ids,
            now,
        )?;
        Ok((Outcome::Waiting, true))
    }

    /// Adds a waiting suggestion of an assistant, or an approved one of the
    /// user. The user's own takes the place of the same pair.
    fn add_suggestion(
        &self,
        rule: &TextReplacement,
        by: Option<(&Assistant, &str)>,
        transcript_ids: &[&str],
        now: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        let (source, state) = match by {
            Some(_) => ("assistant", SuggestionState::Waiting),
            None => ("you", SuggestionState::Approved),
        };
        let now = now.to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO suggestions (id, heard, heard_key, written, reason, source,
                                          assistant_id, transcript_ids, state, created_at,
                                          decided_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT (heard_key, written) DO UPDATE
                 SET state = excluded.state, undos = 0, decided_at = excluded.decided_at",
                params![
                    Uuid::new_v4().to_string(),
                    rule.from,
                    heard_key(&rule.from),
                    rule.to,
                    by.map(|(_, reason)| reason),
                    source,
                    by.map(|(assistant, _)| &assistant.id),
                    serde_json::json!(transcript_ids).to_string(),
                    state.name(),
                    now,
                    by.is_none().then_some(&now),
                ],
            )
            .map_err(CommandError::database)?;
        Ok(())
    }

    /// The user's own fix is a rule now.
    fn own_fix(
        &self,
        rule: &TextReplacement,
        transcript_id: &str,
        now: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        self.add_suggestion(rule, None, &[transcript_id], now)?;
        self.settle_others(rule, now)
    }

    /// This suggestion is a rule now.
    fn suggestion_approved(
        &self,
        suggestion: &Suggestion,
        now: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        self.change_suggestions(
            "state = 'approved', undos = 0, decided_at = ?2",
            "id = ?1",
            params![suggestion.id, now.to_rfc3339()],
        )?;
        self.settle_others(&suggestion.rule(), now)
    }

    /// The user chose `rule` for its phrase, and so against any other that
    /// waits for it.
    fn settle_others(
        &self,
        rule: &TextReplacement,
        now: DateTime<Utc>,
    ) -> Result<(), CommandError> {
        self.change_suggestions(
            "state = 'turned_down', decided_at = ?3",
            "heard_key = ?1 AND written <> ?2 AND state = 'waiting'",
            params![heard_key(&rule.from), rule.to, now.to_rfc3339()],
        )
    }

    /// Marks what waits and is a rule already as approved: Scribe stopped
    /// between the two, or the user added the rule by hand. Answers how many.
    fn approve_what_is_a_rule(
        &self,
        rules: &[TextReplacement],
        now: DateTime<Utc>,
    ) -> Result<usize, CommandError> {
        let mut waiting = self.suggestions("state = 'waiting'", &[])?;
        waiting.retain(|suggestion| is_rule(rules, &suggestion.rule()));
        for suggestion in &waiting {
            self.suggestion_approved(suggestion, now)?;
        }
        Ok(waiting.len())
    }

    fn change_suggestions(
        &self,
        set: &str,
        which: &str,
        values: &[&dyn ToSql],
    ) -> Result<(), CommandError> {
        self.conn
            .execute(
                &format!("UPDATE suggestions SET {set} WHERE {which}"),
                values,
            )
            .map_err(CommandError::database)?;
        Ok(())
    }

    /// How many wait, of this assistant or in all.
    pub(super) fn waiting_suggestions(
        &self,
        assistant_id: Option<&str>,
    ) -> Result<u32, CommandError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM suggestions
                 WHERE state = 'waiting' AND (?1 IS NULL OR assistant_id = ?1)",
                [assistant_id],
                |row| row.get(0),
            )
            .map_err(CommandError::database)
    }

    fn suggestion(&self, id: &str) -> Result<Suggestion, CommandError> {
        let found = self.suggestions("suggestions.id = ?1", &[&id])?.pop();
        found.ok_or_else(|| {
            CommandError::new(
                "suggestion_not_found",
                "This suggestion is no longer there.",
            )
        })
    }

    /// The newest first, and those of one moment in the order they came.
    fn suggestions(
        &self,
        which: &str,
        values: &[&dyn ToSql],
    ) -> Result<Vec<Suggestion>, CommandError> {
        let mut statement = self
            .conn
            .prepare(&format!(
                "SELECT suggestions.id, heard, written, reason, source, assistant_id,
                        assistants.name, transcript_ids, state, undos, suggestions.created_at,
                        decided_at
                 FROM suggestions LEFT JOIN assistants ON assistants.id = assistant_id
                 WHERE {which}
                 ORDER BY suggestions.created_at DESC, suggestions.rowid"
            ))
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map(values, suggestion_from_row)
            .map_err(CommandError::database)?;
        rows.collect::<Result<_, _>>()
            .map_err(CommandError::database)
    }

    fn keep_existing(&self, transcript_ids: &mut Vec<String>) -> Result<(), CommandError> {
        let mut exists = self
            .conn
            .prepare_cached("SELECT 1 FROM transcripts WHERE id = ?1")
            .map_err(CommandError::database)?;
        let mut existing = Vec::with_capacity(transcript_ids.len());
        for id in transcript_ids.drain(..) {
            let found = exists.query_row([&id], |_| Ok(())).optional();
            if found.map_err(CommandError::database)?.is_some() {
                existing.push(id);
            }
        }
        *transcript_ids = existing;
        Ok(())
    }

    /// The person's own dictations a replay looks at, newest first.
    fn last_dictations(&self) -> Result<Vec<Dictation>, CommandError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, created_at, text FROM transcripts
                 WHERE COALESCE(is_note, 0) = 0
                   AND origin IS NOT 'combined' AND origin IS NOT 'assistant'
                 ORDER BY created_at DESC, id DESC LIMIT ?1",
            )
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map([REPLAYED], |row| {
                Ok(Dictation {
                    id: row.get(0)?,
                    created_at: optional_date(row.get(1)?).unwrap_or_default(),
                    text: row.get(2)?,
                })
            })
            .map_err(CommandError::database)?;
        rows.collect::<Result<_, _>>()
            .map_err(CommandError::database)
    }

    /// Changes the words at `place` of one entry, if they are still there.
    fn change_words(
        &self,
        transcript_id: &str,
        place: &Place,
        new: &str,
    ) -> Result<Transcript, CommandError> {
        let entry = self.get_transcript_by_id(transcript_id)?;
        let entry = entry.ok_or_else(entry_changed)?;
        let text = with_words(&entry.text, place, new)?;
        self.update_transcript(transcript_id, &text)
    }
}

fn suggestion_from_row(row: &Row<'_>) -> rusqlite::Result<Suggestion> {
    let source: String = row.get(4)?;
    let assistant_id: Option<String> = row.get(5)?;
    let name: Option<String> = row.get(6)?;
    let transcript_ids: String = row.get(7)?;
    let state: String = row.get(8)?;
    Ok(Suggestion {
        id: row.get(0)?,
        heard: row.get(1)?,
        written: row.get(2)?,
        reason: row.get(3)?,
        source: if source == "you" {
            SuggestionSource::You
        } else {
            SuggestionSource::Assistant {
                id: assistant_id.unwrap_or_default(),
                name: name.unwrap_or_else(|| "An assistant".to_string()),
            }
        },
        transcript_ids: serde_json::from_str(&transcript_ids).unwrap_or_default(),
        state: SuggestionState::from_name(&state),
        undos: row.get(9)?,
        created_at: optional_date(row.get(10)?).unwrap_or_default(),
        decided_at: optional_date(row.get(11)?),
    })
}

#[cfg(test)]
mod tests;
