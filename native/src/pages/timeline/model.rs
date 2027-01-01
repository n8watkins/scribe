//! What the Timeline page shows, with no toolkit in it: the controller keeps
//! one [`TimelineModel`], and `show.rs` hands its views to Slint.
//!
//! The list is flat: a conversation, then what was said in it while it is
//! open, then the next entry of the day, the morning first. A row keeps its
//! id for as long as it is there, so the window can keep its element.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, TimeDelta, Timelike, Utc};
use scribe_core::{ambient::shown, error::CommandError};

use super::engine::{
    About, Asked, Call, CallEnd, CallOnDay, Captures, Conversation, ConversationId, Deletion,
    Dictation, Found, Item, Moment, Now, Open, Phrase, PhraseId, PhraseState, Problem, Reason,
    SavedAs, Side, StartState, Status, Stay, Stretch, StretchKind, Time, Timeline, Uuid,
};
use crate::on_screen::{self, Pick, Question};
pub use crate::on_screen::{Mark, Recording};
use crate::pages::history::model::{Zone, format_count};

/// How many entries of an open conversation show first, and how many more
/// each time: a long one would otherwise build thousands of elements.
pub const SHOWN: usize = 50;

/// How many lines a search lists.
pub const FOUND: usize = 100;

/// What "Delete the last 10 minutes" goes back.
pub const LAST: TimeDelta = TimeDelta::minutes(10);

/// A phrase that was being said when the question was asked is on the
/// Timeline by then: listening cuts at 25 seconds. Until then the engine has
/// to end it for the delete ([`LastMinutes::engine_cuts`]).
pub const STILL_SAID: TimeDelta = TimeDelta::seconds(30);

/// A shorter gap is not listed: its start and its end are the same minute.
const SHORT_GAP: TimeDelta = TimeDelta::seconds(30);

/// What one side of a call missed is listed from here on. A device that is
/// opened again is back sooner.
const SHORT_MISS: TimeDelta = TimeDelta::seconds(5);

/// What both sides missed for the same reason is one row when it began and
/// ended this close together.
const TOGETHER: TimeDelta = TimeDelta::seconds(3);

/// Talk goes on in a conversation until it was quiet for this long.
const QUIET: TimeDelta = TimeDelta::minutes(5);

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

// ---- times and words ---------------------------------------------------------

pub fn local(at: DateTime<Utc>, zone: Zone) -> Moment {
    match zone {
        Zone::Local => at.with_timezone(&Local).fixed_offset(),
        Zone::Fixed(offset) => at.with_timezone(&offset),
    }
}

pub fn of_time(at: Time, zone: Zone) -> Moment {
    local(
        DateTime::from_timestamp_micros(at.0).unwrap_or_default(),
        zone,
    )
}

/// "9:12".
pub fn clock_short(at: Moment) -> String {
    format!("{}:{:02}", at.hour12().1, at.minute())
}

fn half(at: Moment) -> &'static str {
    if at.hour12().0 { "PM" } else { "AM" }
}

/// "9:12 AM".
pub fn clock(at: Moment) -> String {
    format!("{} {}", clock_short(at), half(at))
}

/// "9:14 - 9:52 AM", and "11:50 AM - 12:10 PM".
pub fn range(from: Moment, to: Moment) -> String {
    if half(from) == half(to) && from.date_naive() == to.date_naive() {
        format!("{} - {}", clock_short(from), clock(to))
    } else {
        format!("{} - {}", clock(from), clock(to))
    }
}

/// "Mon, Dec 28".
pub fn day_text(day: NaiveDate, today: NaiveDate) -> String {
    let text = format!(
        "{}, {} {}",
        day.weekday(),
        MONTHS[day.month0() as usize],
        day.day()
    );
    if day.year() == today.year() {
        text
    } else {
        format!("{text}, {}", day.year())
    }
}

/// "Dec 28".
fn short_day(day: NaiveDate, today: NaiveDate) -> String {
    let text = format!("{} {}", MONTHS[day.month0() as usize], day.day());
    if day.year() == today.year() {
        text
    } else {
        format!("{text}, {}", day.year())
    }
}

/// "38 min", "1 h 12 min". Never none: somebody spoke.
fn length(from: Moment, to: Moment) -> String {
    minutes_text(((to - from).num_seconds() as f64 / 60.0).round().max(1.0) as i64)
}

fn minutes_text(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// The text on one line, cut after a word near `most` characters.
pub fn shorten(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let cut: String = line.chars().take(most).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(cut, _)| cut);
    format!("{}…", cut.trim_end_matches([',', '.', ';', ':']))
}

/// "3 phrases and 1 dictation".
fn counts(phrases: usize, dictations: usize) -> String {
    let phrases = (phrases > 0).then(|| format_count(phrases as u64, "phrase"));
    let dictations = (dictations > 0).then(|| format_count(dictations as u64, "dictation"));
    match (phrases, dictations) {
        (Some(phrases), Some(dictations)) => format!("{phrases} and {dictations}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => "Nothing".into(),
    }
}

/// Why nothing was heard, after "Not listening: ".
fn why(reason: Option<Reason>) -> &'static str {
    match reason {
        Some(Reason::Paused) => "you paused it",
        Some(Reason::Locked) => "PC locked",
        Some(Reason::Asleep) => "PC asleep",
        Some(Reason::NobodyAnswered) => "nobody answered",
        Some(Reason::NotRunning) => "Scribe was closed",
        Some(Reason::Call) => "another app was using the microphone",
        Some(Reason::Guest) => "waiting for everyone to say yes",
        Some(Reason::Unplugged) => "no microphone",
        Some(Reason::Muted) => "microphone muted",
        Some(Reason::DiskFull) => "the drive was full",
        Some(Reason::Problem) | None => "something went wrong",
    }
}

/// What one side of a call missed, and why. `None`: both.
fn missing(side: Option<Side>, reason: Option<Reason>) -> String {
    let whose = match side {
        Some(Side::Me) => "Your side is missing",
        Some(Side::Them) => "Their side is missing",
        None => "Both sides are missing",
    };
    let why = match (side, reason) {
        // There is no microphone on that side.
        (Some(Side::Them), Some(Reason::Unplugged)) => "the call's sound could not be recorded",
        _ => why(reason),
    };
    format!("{whose}: {why}")
}

/// Why the recording of a call ended, after "Recording ended at 8:14 PM: ".
fn why_it_ended(call: &Call) -> String {
    match call.ended_by {
        // Stop, and every other way of the user's to close the microphone.
        Some(CallEnd::Stopped) => "you stopped it".into(),
        Some(CallEnd::AppClosed) => format!("{} was closed", call.app_name),
        Some(CallEnd::AppLetGo) => format!("{} stopped using the microphone", call.app_name),
        Some(CallEnd::Locked) => "the PC was locked".into(),
        Some(CallEnd::DiskFull) => "the drive was full".into(),
        Some(CallEnd::Quit) => "Scribe was closed".into(),
        Some(CallEnd::Crashed) => "Scribe stopped unexpectedly".into(),
        Some(CallEnd::Problem) | None => "something went wrong".into(),
    }
}

/// A call's title until it has one of its own.
pub fn call_title(call: &Call) -> String {
    format!("Call in {}", call.app_name)
}

fn gap_mark(reason: Option<Reason>) -> Mark {
    match reason {
        Some(Reason::Paused | Reason::Call) => Mark::Paused,
        Some(Reason::Locked | Reason::Asleep | Reason::NobodyAnswered | Reason::NotRunning) => {
            Mark::Away
        }
        Some(Reason::Guest) => Mark::Answer,
        _ => Mark::Problem,
    }
}

/// Whether nothing was heard in it. "Not at the PC" lies over talk, and what
/// the PC plays is no reason not to listen.
fn is_gap(stretch: &Stretch) -> bool {
    match stretch.kind {
        StretchKind::Gap | StretchKind::Away => true,
        StretchKind::Playback | StretchKind::Unconfirmed => false,
    }
}

/// What a phrase or a conversation is marked with, "" for nothing. That
/// nobody said they were at the PC hides neither of the others.
fn badge(private: bool, edited: bool, unconfirmed: bool) -> String {
    let own = match (private, edited) {
        (true, _) => "Private",
        (false, true) => "Edited",
        (false, false) => "",
    };
    match (own, unconfirmed) {
        (own, false) => own.into(),
        ("", true) => "Not at the PC".into(),
        (own, true) => format!("{own}, not at the PC"),
    }
}

// ---- the header --------------------------------------------------------------

/// The button beside the status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Main {
    #[default]
    None,
    /// "Pause", with the arrow for the other ways.
    Pause,
    Resume,
    TurnOn,
    SetUp,
    /// "Stop": ends the recording of the call.
    StopRecording,
    /// It could not start.
    TryAgain,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub mark: Mark,
    pub text: String,
    pub main: Main,
}

// ---- the list ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Conversation,
    Phrase,
    /// "44 more phrases", "44 phrases before this".
    More,
    /// A dictation, a note or pasted audio.
    Dictation,
    Gap,
    /// A line a search found.
    Found,
    /// What one side of a call missed.
    Missing,
    /// When and why the recording of a call ended.
    End,
}

/// What a dictation was saved as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tag {
    #[default]
    Dictation,
    Note,
    Audio,
}

impl Tag {
    fn of(saved_as: SavedAs) -> Self {
        match saved_as {
            SavedAs::Text => Tag::Dictation,
            SavedAs::Note => Tag::Note,
            SavedAs::Audio => Tag::Audio,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tag::Dictation => "Dictation",
            Tag::Note => "Note",
            Tag::Audio => "Pasted audio",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub kind: Kind,
    /// In a conversation's box, and its last row there.
    pub inside: bool,
    pub last: bool,
    pub time: String,
    pub text: String,
    pub duration: String,
    /// "Private", "Edited", "Not at the PC".
    pub badge: String,
    pub mark: Mark,
    pub tag: Tag,
    /// Open (a conversation) or ticked (a phrase).
    pub on: bool,
    /// Its words are Scribe's, not what was said.
    pub faint: bool,
    pub has_sound: bool,
    pub playing: bool,
    pub can_edit: bool,
    /// Whose words they are, on a call.
    pub side: Option<Side>,
    /// It belongs to a recorded call, which is still recorded.
    pub call: bool,
    pub live: bool,
}

/// The lines an open conversation shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    from: usize,
    to: usize,
    /// The newest lines of a call that is being recorded. What is said is
    /// added, and the oldest of them go again.
    follows: bool,
}

impl Part {
    const FIRST: Self = Self {
        from: 0,
        to: SHOWN,
        follows: false,
    };

    fn newest(lines: usize) -> Self {
        Self {
            from: lines.saturating_sub(SHOWN),
            to: usize::MAX,
            follows: true,
        }
    }
}

pub fn conversation_row(id: ConversationId) -> String {
    format!("c{}", id.0)
}

pub fn phrase_row(id: PhraseId) -> String {
    format!("p{}", id.0)
}

fn item_row(item: Item) -> String {
    match item {
        Item::Phrase(id) => phrase_row(id),
        Item::Dictation(id) => format!("d{}", id.0),
    }
}

/// The number in a row's id, if it begins with `kind`.
fn number(row: &str, kind: char) -> Option<i64> {
    row.strip_prefix(kind)?.parse().ok()
}

pub fn conversation_of(row: &str) -> Option<ConversationId> {
    number(row, 'c')
        .or_else(|| number(row, 'm'))
        .or_else(|| number(row, 'b'))
        .map(ConversationId)
}

pub fn phrase_of(row: &str) -> Option<PhraseId> {
    number(row, 'p').map(PhraseId)
}

/// Whether a phrase is talk to show. What the speech engine made up, and
/// sound without words, are not.
fn is_talk(phrase: &Phrase) -> bool {
    matches!(
        phrase.state,
        PhraseState::Done | PhraseState::Pending | PhraseState::Failed
    )
}

/// What a phrase reads as, and whether those are Scribe's own words.
fn reads(phrase: &Phrase) -> (String, bool) {
    match (&phrase.text, phrase.state) {
        (Some(text), _) => (text.clone(), false),
        (None, PhraseState::Pending) => ("Waiting for its text".into(), true),
        (None, _) => ("No text could be made of this".into(), true),
    }
}

// ---- menus and dialogs -------------------------------------------------------

/// Which button opened the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOf {
    /// The arrow beside Pause.
    Pause,
    Conversation(ConversationId),
    /// The ticked phrases.
    Ticked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Minutes.
    PauseFor(u32),
    Guest,
    Stay(Stay),
    Note(ConversationId),
    Rename(ConversationId),
    /// With the one above, the first of the two.
    Join(ConversationId, ConversationId),
    Export(ConversationId),
    Private(ConversationId, bool),
    Delete(ConversationId),
    ExportTicked,
    TickedPrivate(bool),
    Split(PhraseId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// `None` for a heading.
    pub choice: Option<Choice>,
    pub text: &'static str,
    pub note: &'static str,
    /// A line above it.
    pub rule: bool,
    pub danger: bool,
}

impl MenuItem {
    fn new(choice: Choice, text: &'static str) -> Self {
        Self {
            choice: Some(choice),
            text,
            note: "",
            rule: false,
            danger: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editing {
    Phrase(PhraseId),
    Title(ConversationId),
}

/// The dialog for new words, or for a conversation's title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub what: Editing,
    pub text: String,
    /// What was heard, when the phrase reads differently now.
    pub heard: Option<String>,
    pub busy: bool,
    pub error: Option<String>,
}

/// "Delete the last 10 minutes?"
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastMinutes {
    /// The minutes count back from here, whenever Delete is pressed. While
    /// there is nothing in them this moves along with the clock.
    pub asked: DateTime<Utc>,
    /// What was said in them, once it was read.
    pub said: Option<Vec<Said>>,
    /// Something of them is there that has no words.
    pub sound: bool,
    /// "Show what was heard".
    pub open: bool,
    /// "Also delete the dictation from History".
    pub in_history: bool,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub item: Item,
    pub at: Moment,
    pub text: String,
}

impl LastMinutes {
    pub fn new(asked: DateTime<Utc>) -> Self {
        Self {
            asked,
            said: None,
            sound: false,
            open: false,
            in_history: false,
            busy: false,
            error: None,
        }
    }

    pub fn from(&self) -> DateTime<Utc> {
        self.asked - LAST
    }

    /// Whether some of it was said in the range: whole phrases go, where the
    /// range cuts through one.
    fn has(&self, from: Moment, to: Moment) -> bool {
        from < self.asked && to > self.from()
    }

    /// All there is of the range, with the sound that has no words.
    pub fn items(&self, days: &[Timeline]) -> Vec<Item> {
        days.iter()
            .flat_map(|day| {
                let phrases = day.phrases.iter();
                let dictations = day.dictations.iter();
                phrases
                    .filter(|p| self.has(p.started_at, p.ended_at))
                    .map(|p| Item::Phrase(p.id))
                    .chain(
                        dictations
                            .filter(|d| self.has(d.started_at, d.ended_at))
                            .map(|d| Item::Dictation(d.id)),
                    )
            })
            .collect()
    }

    /// The range was read.
    pub fn found(&mut self, days: &[Timeline]) {
        let said = self.read(days);
        self.sound = self.items(days).len() > said.len();
        self.said = Some(said);
    }

    /// There is nothing in the range.
    pub fn is_empty(&self) -> bool {
        !self.sound && self.said.as_ref().is_some_and(Vec::is_empty)
    }

    /// What the question says of the range.
    fn read(&self, days: &[Timeline]) -> Vec<Said> {
        let inside = |from, to| self.has(from, to);
        let mut said = Vec::new();
        for day in days {
            let talk = day.phrases.iter().filter(|phrase| is_talk(phrase));
            said.extend(
                talk.filter(|phrase| inside(phrase.started_at, phrase.ended_at))
                    .map(|phrase| Said {
                        item: Item::Phrase(phrase.id),
                        at: phrase.started_at,
                        text: reads(phrase).0,
                    }),
            );
            said.extend(
                day.dictations
                    .iter()
                    .filter(|dictation| inside(dictation.started_at, dictation.ended_at))
                    .map(|dictation| Said {
                        item: Item::Dictation(dictation.id),
                        at: dictation.started_at,
                        text: dictation.text.clone(),
                    }),
            );
        }
        said.sort_by_key(|said| said.at);
        said
    }

    fn count(&self) -> (usize, usize) {
        let said = self.said.as_deref().unwrap_or_default();
        let phrases = said
            .iter()
            .filter(|said| matches!(said.item, Item::Phrase(_)))
            .count();
        (phrases, said.len() - phrases)
    }

    pub fn dictations(&self) -> usize {
        self.count().1
    }

    /// History's names of the dictations in the range: what "Also delete the
    /// dictation from History" is about. One that began after the question is
    /// none of them, even if the engine deletes it here
    /// ([`Self::engine_cuts`]).
    pub fn history_ids(&self, days: &[Timeline]) -> Vec<String> {
        days.iter()
            .flat_map(|day| &day.dictations)
            .filter(|dictation| self.has(dictation.started_at, dictation.ended_at))
            .map(|dictation| dictation.history_id.clone())
            .collect()
    }

    fn when(&self, zone: Zone) -> String {
        range(local(self.from(), zone), local(self.asked, zone)).replace(" - ", " to ")
    }

    /// The range and what is in it.
    pub fn text(&self, zone: Zone) -> String {
        let when = self.when(zone);
        if self.said.is_none() {
            return format!("{when}. Their text and audio go from the Timeline.");
        }
        let (phrases, dictations) = self.count();
        if phrases + dictations == 0 {
            return format!(
                "{when}: nothing is on the Timeline yet. What is being said right now goes too."
            );
        }
        let their = if phrases + dictations == 1 {
            "Its"
        } else {
            "Their"
        };
        format!(
            "{when}: {}. {their} text and audio go from the Timeline.",
            counts(phrases, dictations)
        )
    }

    /// Whether a sentence from before the question may still be on its way.
    /// Then the engine deletes everything up to now; later, exactly what was
    /// said in the range goes, and nothing after the question.
    pub fn engine_cuts(&self, now: DateTime<Utc>) -> bool {
        now - self.asked <= STILL_SAID
    }
}

/// The notice after a delete: `gone` says what went, and the rest what a
/// delete can't recall. `kept` of its dictations stay in History, the newest
/// ones.
pub fn deleted_text(gone: &str, deletion: &Deletion, zone: Zone, kept: usize) -> String {
    let mut text = gone.to_string();
    text += &match (kept, deletion.dictations.len()) {
        (0, _) => String::new(),
        (1, 1) => " History still has its copy of the dictation.".into(),
        (1, _) => " History still has its copy of the newest dictation.".into(),
        (_, all) if kept == all => " History still has its copies of the dictations.".into(),
        _ => format!(" History still has its copies of the {kept} newest dictations."),
    };
    text += match deletion.notes.len() {
        0 => "",
        1 => " A note made from it is still in History.",
        _ => " Notes made from it are still in History.",
    };
    if let Some(sent) = deletion.sent.first() {
        text += &format!(
            " Part of this went to {} at {}.",
            sent.recipient,
            clock(local(sent.at, zone))
        );
    }
    text
}

/// What a note, a copy or an export left out; "" when nothing.
pub fn left_out(private: usize, missing: usize) -> String {
    let mut text = String::new();
    if private > 0 {
        text += &format!(
            " {} left out.",
            match private {
                1 => "1 private phrase was".into(),
                _ => format!("{} were", format_count(private as u64, "private phrase")),
            }
        );
    }
    if missing > 0 {
        text += &format!(
            " {} no text yet.",
            match missing {
                1 => "1 phrase has".into(),
                _ => format!("{} have", format_count(missing as u64, "phrase")),
            }
        );
    }
    text
}

// ---- the page's state --------------------------------------------------------

/// A question, by what an answer to it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// About a call that can be recorded.
    Call(u64),
    Listening(Asked),
}

#[derive(Clone, Debug)]
pub struct TimelineModel {
    pub zone: Zone,
    /// How listening is doing was read, so that `now` says something.
    pub known: bool,
    pub now: Now,
    pub time: DateTime<Utc>,
    pub day: NaiveDate,
    /// The day was read, so an empty list means that nothing was said.
    pub loaded: bool,
    pub timeline: Timeline,
    pub open: Option<Open>,
    /// The recorded calls among the day's conversations.
    pub calls: Vec<CallOnDay>,
    /// The recording was told to stop.
    pub stopping: Option<Uuid>,
    /// The question whose last answer could not be taken.
    pub not_taken: Option<Waiting>,
    pub query: String,
    /// What the search found; `None` while there is none.
    pub found: Option<Vec<Found>>,
    /// The open conversations, and what each shows.
    pub opened: HashMap<i64, Part>,
    /// The call that was opened by itself because it is being recorded.
    greeted: Option<Uuid>,
    pub ticked: HashSet<i64>,
    pub playing: Option<Item>,
    /// The conversation whose phrases play one after the other.
    pub playing_all: Option<ConversationId>,
    pub menu: Option<MenuOf>,
    pub edit: Option<Edit>,
    pub last: Option<LastMinutes>,
    /// The row to bring into view, once.
    pub reveal: Option<String>,
    pub error: Option<String>,
}

impl Default for TimelineModel {
    fn default() -> Self {
        Self::new(Zone::default(), Utc::now())
    }
}

/// An entry of the day, by when it began.
enum Entry<'a> {
    Conversation(&'a Conversation, Vec<Line<'a>>),
    /// Outside every conversation.
    Line(Line<'a>),
    Gap(Moment, Option<Moment>, Option<Reason>),
}

#[derive(Clone, Copy)]
enum Line<'a> {
    Phrase(&'a Phrase),
    Dictation(&'a Dictation),
    Missing(Missing),
}

/// What one side of a call missed, or both for the same reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Missing {
    side: Option<Side>,
    reason: Option<Reason>,
    from: Moment,
    to: Option<Moment>,
}

impl Missing {
    fn is_the_other_half_of(&self, other: &Self) -> bool {
        let near = |one: Moment, other: Moment| (one - other).abs() <= TOGETHER;
        let ends = match (self.to, other.to) {
            (Some(one), Some(other)) => near(one, other),
            (one, other) => one == other,
        };
        self.reason == other.reason && near(self.from, other.from) && ends
    }
}

impl Line<'_> {
    fn at(self) -> Moment {
        match self {
            Line::Phrase(phrase) => phrase.started_at,
            Line::Dictation(dictation) => dictation.started_at,
            Line::Missing(missing) => missing.from,
        }
    }

    fn is_said(self) -> bool {
        !matches!(self, Line::Missing(_))
    }
}

impl TimelineModel {
    pub fn new(zone: Zone, time: DateTime<Utc>) -> Self {
        Self {
            zone,
            known: false,
            now: Now::default(),
            time,
            day: local(time, zone).date_naive(),
            loaded: false,
            timeline: Timeline::default(),
            open: None,
            calls: Vec::new(),
            stopping: None,
            not_taken: None,
            query: String::new(),
            found: None,
            opened: HashMap::new(),
            greeted: None,
            ticked: HashSet::new(),
            playing: None,
            playing_all: None,
            menu: None,
            edit: None,
            last: None,
            reveal: None,
            error: None,
        }
    }

    pub fn today(&self) -> NaiveDate {
        local(self.time, self.zone).date_naive()
    }

    pub fn is_today(&self) -> bool {
        self.day >= self.today()
    }

    pub fn phrase(&self, id: PhraseId) -> Option<&Phrase> {
        self.timeline.phrases.iter().find(|phrase| phrase.id == id)
    }

    pub fn dictation(&self, row: &str) -> Option<&Dictation> {
        let id = number(row, 'd')?;
        self.timeline.dictations.iter().find(|d| d.id.0 == id)
    }

    pub fn conversation(&self, id: ConversationId) -> Option<&Conversation> {
        self.timeline.conversations.iter().find(|c| c.id == id)
    }

    /// Another day, with nothing of the last one.
    pub fn go_to(&mut self, day: NaiveDate) {
        self.day = day.min(self.today());
        self.loaded = false;
        self.timeline = Timeline::default();
        self.open = None;
        self.calls.clear();
        self.opened.clear();
        self.greeted = None;
        self.ticked.clear();
        self.query.clear();
        self.found = None;
    }

    /// The day was read again. What is gone is not ticked any more.
    pub fn read(&mut self, timeline: Timeline, open: Option<Open>, calls: Vec<CallOnDay>) {
        let first = !self.loaded;
        self.loaded = true;
        self.timeline = timeline;
        self.open = open;
        self.calls = calls;
        self.follow_the_recording(first);
        let there: HashSet<i64> = self.timeline.phrases.iter().map(|p| p.id.0).collect();
        self.ticked.retain(|id| there.contains(id));
    }

    // ---- recorded calls ----

    /// The call that is being recorded.
    pub fn recording(&self) -> Option<&Recording> {
        self.now.shown.as_ref()?.recording.as_ref()
    }

    fn is_live(&self, call: &Call) -> bool {
        self.recording()
            .is_some_and(|recording| recording.id == call.uuid)
    }

    /// The recorded call that a conversation is.
    pub fn call(&self, id: ConversationId) -> Option<&CallOnDay> {
        self.calls
            .iter()
            .find(|on_day| on_day.call.conversation == Some(id))
    }

    /// The call that is being recorded opens by itself, once, at its newest
    /// words. On a page that just opened (`first`) they come into view.
    fn follow_the_recording(&mut self, first: bool) {
        let recorded = self.recording().map(|recording| recording.id);
        self.stopping.take_if(|call| Some(*call) != recorded);
        let live = self.calls.iter().find(|one| self.is_live(&one.call));
        let Some((call, id)) = live.and_then(|one| Some((one.call.uuid, one.call.conversation?)))
        else {
            return;
        };
        let lines = self.lines_of(id);
        let count = lines.len();
        let Some(last) = lines.last().map(|line| self.line_row(*line).id) else {
            return;
        };
        if self.greeted != Some(call) {
            self.greeted = Some(call);
            self.opened.insert(id.0, Part::newest(count));
            if first {
                self.reveal = Some(last);
            }
        } else if let Some(part) = self.opened.get_mut(&id.0)
            && part.follows
            && count > part.from + 4 * SHOWN
        {
            part.from = count - 2 * SHOWN;
        }
    }

    fn lines_of(&self, id: ConversationId) -> Vec<Line<'_>> {
        self.entries()
            .into_iter()
            .find_map(|(_, entry)| match entry {
                Entry::Conversation(conversation, lines) if conversation.id == id => Some(lines),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// A conversation's row, "44 more phrases" or "44 phrases before this".
    pub fn toggle(&mut self, row: &str) {
        let Some(id) = conversation_of(row) else {
            return;
        };
        if row.starts_with('c') {
            if self.opened.remove(&id.0).is_none() {
                let live = self.call(id).is_some_and(|one| self.is_live(&one.call));
                let part = match live {
                    true => Part::newest(self.lines_of(id).len()),
                    false => Part::FIRST,
                };
                self.opened.insert(id.0, part);
            }
        } else if let Some(part) = self.opened.get_mut(&id.0) {
            if row.starts_with('b') {
                part.from = part.from.saturating_sub(2 * SHOWN);
                part.follows = false;
            } else {
                part.to = part.to.saturating_add(2 * SHOWN);
            }
        }
    }

    /// What of `from..to` is no recorded call: those are on the Timeline
    /// themselves.
    fn outside_calls(&self, from: Moment, to: Option<Moment>) -> Vec<(Moment, Option<Moment>)> {
        let mut left = vec![(from, to)];
        for CallOnDay { call, .. } in &self.calls {
            left = left
                .into_iter()
                .flat_map(|(from, to)| {
                    let begins = call.started_at;
                    let before = (from < begins)
                        .then(|| (from, Some(to.map_or(begins, |to| to.min(begins)))));
                    let after = call
                        .ended_at
                        .filter(|end| to.is_none_or(|to| to > *end))
                        .map(|end| (from.max(end), to));
                    [before, after]
                })
                .flatten()
                .collect();
        }
        left
    }

    /// What the sides of a call missed, for both in one where it is the same.
    fn missed(&self, on_day: &CallOnDay) -> Vec<Missing> {
        let mut missed: Vec<Missing> = Vec::new();
        for gap in &on_day.gaps {
            let one = Missing {
                side: Some(gap.side),
                reason: gap.gap.reason,
                from: gap.gap.started_at,
                // One that was still open when the recording ended.
                to: gap.gap.ended_at.or(on_day.call.ended_at),
            };
            let until = one.to.map_or(self.time, |to| to.to_utc());
            if until - one.from.to_utc() < SHORT_MISS {
                continue;
            }
            let other = missed.iter_mut().find(|other| {
                other.side.is_some_and(|side| side != gap.side) && other.is_the_other_half_of(&one)
            });
            match other {
                Some(other) => other.side = None,
                None => missed.push(one),
            }
        }
        missed
    }

    // ---- the header ----

    /// The words and the mark are the tray's and the mark's on the screen
    /// (`on_screen`), and so is what the button does, but
    /// for two things: a question has its own two answers right below, and
    /// this page is where the others lead to.
    pub fn header(&self) -> Header {
        if !self.known {
            return Header::default();
        }
        let shown = self.now.shown.as_ref();
        if let Some(recording) = self.recording() {
            return Header {
                mark: Mark::Recording,
                // Since when is what the clock beside it says.
                text: match recording.paused {
                    true => recording.text.clone(),
                    false => format!("Recording {}", recording.app),
                },
                main: Main::StopRecording,
            };
        }
        let Some(shown) = shown.filter(|shown| shown.has_a_mark()) else {
            let (mark, text, main) = match self.now.start {
                StartState::CannotStart(why) => (Mark::Problem, why.text(), Main::TryAgain),
                StartState::Opening => (Mark::None, "Starting to listen", Main::None),
                // Open: it closes right now.
                StartState::NotSetUp | StartState::Open => {
                    (Mark::None, "Listening is off", Main::SetUp)
                }
            };
            let text = text.into();
            return Header { mark, text, main };
        };
        let asked = self.now.question.as_ref().map(|asked| &asked.about);
        let main = match (asked, shown.main) {
            (Some(About::Guest | About::Call { .. }), _) => Main::None,
            (_, on_screen::Main::Listening(offers)) => match offers {
                shown::Main::TurnOn => Main::TurnOn,
                // "Are you still here?" can be answered below, or with a pause.
                shown::Main::Pause | shown::Main::KeepListening => Main::Pause,
                // The question was put away; Resume brings it back.
                shown::Main::Resume | shown::Main::Answer => Main::Resume,
            },
            (_, on_screen::Main::StopRecording | on_screen::Main::OpenTimeline) => Main::None,
        };
        Header {
            mark: shown.mark,
            text: shown.text.clone(),
            main,
        }
    }

    /// Why the question is still there, or "".
    pub fn answer_failed(&self) -> &'static str {
        match self.question() {
            Some(question) if self.not_taken == self.waiting() => question.failed,
            _ => "",
        }
    }

    /// The question about a call that the card on the screen has, for an
    /// answer to the call.
    fn call_question(&self) -> Option<&on_screen::Asking> {
        let asking = self.now.shown.as_ref()?.question.as_ref()?;
        let mut answers = asking.question.answers.iter();
        answers
            .any(|one| matches!(one.pick, Pick::Call(_)))
            .then_some(asking)
    }

    /// Which question waits, for an answer that names it.
    pub fn waiting(&self) -> Option<Waiting> {
        match self.call_question() {
            Some(asking) => Some(Waiting::Call(asking.number)),
            None => self.now.question.clone().map(Waiting::Listening),
        }
    }

    /// The question that waits, in the words the card on the screen has.
    pub fn question(&self) -> Option<Question> {
        if let Some(asking) = self.call_question() {
            let mut question = asking.question.clone();
            if self.recording().is_some() {
                // The line above it says already that the recording waits.
                question.words.clear();
            }
            return Some(question);
        }
        let asked = self.now.question.as_ref()?;
        let words = |at| clock(of_time(at, self.zone));
        Some((&shown::question(&asked.about, asked.since, words)).into())
    }

    /// "Text is 4 min behind", or "" while it keeps up.
    pub fn behind_text(&self) -> String {
        match self.now.behind {
            ..1 => String::new(),
            minutes => format!("Text is {} behind", minutes_text(minutes)),
        }
    }

    /// The pausing key as its keycap shows it: "Ctrl Alt L".
    pub fn key_text(&self) -> String {
        self.now.key.replace("Backquote", "~").replace('+', " ")
    }

    /// What the list is, for a screen reader; another one begins at its top.
    pub fn list_label(&self) -> String {
        match &self.found {
            Some(_) => format!("Found for {}", self.query),
            None => format!("Timeline of {}", day_text(self.day, self.today())),
        }
    }

    /// Under a search that found more than it lists.
    pub fn cut_text(&self) -> String {
        match &self.found {
            Some(found) if found.len() >= FOUND => {
                format!("These are the latest {FOUND}. Add a word to find fewer.")
            }
            _ => String::new(),
        }
    }

    // ---- the list ----

    /// Said while nobody confirmed being at the PC.
    fn is_unconfirmed(&self, phrase: &Phrase) -> bool {
        self.timeline.stretches.iter().any(|stretch| {
            stretch.kind == StretchKind::Unconfirmed
                && stretch.started_at < phrase.ended_at
                && stretch.ended_at.is_none_or(|to| to > phrase.started_at)
        })
    }

    fn entries(&self) -> Vec<(DateTime<Utc>, Entry<'_>)> {
        let mut inside: HashMap<i64, Vec<Line<'_>>> = HashMap::new();
        let mut entries = Vec::new();
        let known: HashSet<i64> = self.timeline.conversations.iter().map(|c| c.id.0).collect();
        for phrase in self.timeline.phrases.iter().filter(|p| is_talk(p)) {
            match phrase.conversation.filter(|id| known.contains(&id.0)) {
                Some(id) => inside.entry(id.0).or_default().push(Line::Phrase(phrase)),
                None => entries.push((
                    phrase.started_at.to_utc(),
                    Entry::Line(Line::Phrase(phrase)),
                )),
            }
        }
        for dictation in &self.timeline.dictations {
            let around = self.timeline.conversations.iter().find(|c| {
                c.started_at <= dictation.started_at
                    && dictation.started_at <= c.ended_at
                    && inside.contains_key(&c.id.0)
            });
            let line = Line::Dictation(dictation);
            match around {
                Some(c) => inside.entry(c.id.0).or_default().push(line),
                None => entries.push((dictation.started_at.to_utc(), Entry::Line(line))),
            }
        }
        for conversation in &self.timeline.conversations {
            // One of which every phrase was deleted, or none is talk.
            let Some(mut lines) = inside.remove(&conversation.id.0) else {
                continue;
            };
            if let Some(on_day) = self.call(conversation.id) {
                lines.extend(self.missed(on_day).into_iter().map(Line::Missing));
            }
            lines.sort_by_key(|line| line.at());
            let first = lines[0].at().to_utc();
            entries.push((first, Entry::Conversation(conversation, lines)));
        }
        let gaps = self
            .timeline
            .stretches
            .iter()
            .filter(|stretch| is_gap(stretch))
            .map(|stretch| (stretch.started_at, stretch.ended_at, stretch.reason));
        let open = self
            .open
            .map(|open| (local(open.since, self.zone), None, Some(open.reason)));
        let gaps = gaps.chain(open).flat_map(|(from, to, reason)| {
            let left = self.outside_calls(from, to).into_iter();
            left.map(move |(from, to)| (from, to, reason))
        });
        for (from, to, reason) in gaps {
            let long = to.map_or(self.time, |to| to.to_utc()) - from.to_utc() >= SHORT_GAP;
            // The open one may have been written down already.
            let twice = to.is_none()
                && entries.iter().any(|(at, entry)| {
                    matches!(entry, Entry::Gap(_, None, _)) && *at == from.to_utc()
                });
            if long && !twice {
                entries.push((from.to_utc(), Entry::Gap(from, to, reason)));
            }
        }
        entries.sort_by_key(|(at, _)| *at);
        entries
    }

    pub fn rows(&self) -> Vec<Row> {
        if let Some(found) = &self.found {
            return found.iter().map(|found| self.found_row(found)).collect();
        }
        let mut rows = Vec::new();
        for (_, entry) in self.entries() {
            match entry {
                Entry::Conversation(conversation, lines) => {
                    self.conversation_rows(conversation, &lines, &mut rows);
                }
                Entry::Line(line) => rows.push(self.line_row(line)),
                Entry::Gap(from, to, reason) => rows.push(self.gap_row(from, to, reason)),
            }
        }
        rows
    }

    fn conversation_rows(
        &self,
        conversation: &Conversation,
        lines: &[Line<'_>],
        rows: &mut Vec<Row>,
    ) {
        let shown = self.opened.get(&conversation.id.0).copied();
        let call = self.call(conversation.id).map(|on_day| &on_day.call);
        let live = call.is_some_and(|call| self.is_live(call));
        // Somebody may go on talking.
        let going_on = match call {
            Some(_) => live,
            None => {
                self.now.status == Some(Status::Listening)
                    && self.time - conversation.ended_at.to_utc() < QUIET
            }
        };
        // A call is as long as its recording, also where nobody spoke.
        let (from, to) = match call {
            Some(call) if live => (call.started_at, local(self.time, self.zone)),
            Some(call) => (
                call.started_at,
                call.ended_at.unwrap_or(conversation.ended_at),
            ),
            None => (conversation.started_at, conversation.ended_at),
        };
        let begins = rows.len();
        rows.push(Row {
            id: conversation_row(conversation.id),
            kind: Kind::Conversation,
            last: shown.is_none(),
            time: if going_on {
                format!("{} - now", clock(from))
            } else {
                range(from, to)
            },
            text: self.title(conversation, lines),
            duration: length(from, to),
            // For some of it is enough: open, each phrase says so itself.
            badge: badge(
                conversation.private,
                false,
                lines.iter().any(|line| match line {
                    Line::Phrase(phrase) => self.is_unconfirmed(phrase),
                    Line::Dictation(_) | Line::Missing(_) => false,
                }),
            ),
            on: shown.is_some(),
            has_sound: lines.iter().any(|line| match line {
                Line::Phrase(phrase) => phrase.audio.is_some(),
                Line::Dictation(_) | Line::Missing(_) => false,
            }),
            playing: self.playing_all == Some(conversation.id),
            ..Row::default()
        });
        if let Some(part) = shown {
            self.part_rows(conversation.id, lines, part, rows);
            if let Some(call) = call.filter(|_| !live) {
                rows.push(Row {
                    id: format!("e{}", conversation.id.0),
                    kind: Kind::End,
                    inside: true,
                    text: format!(
                        "Recording ended at {}: {}.{}",
                        clock(to),
                        why_it_ended(call),
                        match call.captures {
                            Some(Captures::Everything) => " It has everything this PC played.",
                            _ => "",
                        }
                    ),
                    ..Row::default()
                });
            }
        }
        if let Some(row) = rows.last_mut() {
            row.last = true;
        }
        for row in &mut rows[begins..] {
            row.call = call.is_some();
            row.live = live;
        }
    }

    /// The lines that show of an open conversation, and how many more there
    /// are on both sides of them.
    fn part_rows(&self, id: ConversationId, lines: &[Line<'_>], part: Part, rows: &mut Vec<Row>) {
        let said = |lines: &[Line<'_>]| lines.iter().filter(|line| line.is_said()).count() as u64;
        let more = |kind: char, text: String| Row {
            id: format!("{kind}{}", id.0),
            kind: Kind::More,
            inside: true,
            text,
            ..Row::default()
        };
        // Where nothing was said there are no "more phrases": it shows.
        let mut to = part.to.min(lines.len());
        if said(&lines[to..]) == 0 {
            to = lines.len();
        }
        let mut from = part.from.min(to);
        if said(&lines[..from]) == 0 {
            from = 0;
        }
        if from > 0 {
            let before = format_count(said(&lines[..from]), "phrase");
            rows.push(more('b', format!("{before} before this")));
        }
        for line in &lines[from..to] {
            rows.push(Row {
                inside: true,
                last: false,
                ..self.line_row(*line)
            });
        }
        if to < lines.len() {
            rows.push(more('m', format_count(said(&lines[to..]), "more phrase")));
        }
    }

    /// The conversation's title, or its first words in quotes. A call is named
    /// after its app.
    fn title(&self, conversation: &Conversation, lines: &[Line<'_>]) -> String {
        if let Some(title) = &conversation.title {
            return title.clone();
        }
        if let Some(on_day) = self.call(conversation.id) {
            return call_title(&on_day.call);
        }
        let words = lines.iter().find_map(|line| match line {
            Line::Phrase(phrase) => phrase.text.as_deref(),
            Line::Dictation(_) | Line::Missing(_) => None,
        });
        match words {
            Some(words) => format!("\"{}\"", shorten(words, 80)),
            None => "Waiting for its text".into(),
        }
    }

    fn line_row(&self, line: Line<'_>) -> Row {
        match line {
            Line::Phrase(phrase) => {
                let (text, faint) = reads(phrase);
                Row {
                    id: phrase_row(phrase.id),
                    kind: Kind::Phrase,
                    last: true,
                    time: format!(
                        "{}:{:02}",
                        clock_short(phrase.started_at),
                        phrase.started_at.second()
                    ),
                    text,
                    badge: badge(phrase.private, phrase.edited, self.is_unconfirmed(phrase)),
                    on: self.ticked.contains(&phrase.id.0),
                    faint,
                    has_sound: phrase.audio.is_some(),
                    playing: self.playing == Some(Item::Phrase(phrase.id)),
                    // One that waits would lose what is typed to its text.
                    can_edit: phrase.state != PhraseState::Pending,
                    side: self.side(phrase),
                    ..Row::default()
                }
            }
            Line::Missing(missed) => {
                let (from, to) = (missed.from, missed.to);
                Row {
                    id: format!("x{}", from.timestamp_millis()),
                    kind: Kind::Missing,
                    time: match to {
                        // Both times would read the same.
                        Some(to) if clock(from) == clock(to) => clock(from),
                        Some(to) => range(from, to),
                        None => format!("{} - now", clock(from)),
                    },
                    text: missing(missed.side, missed.reason),
                    side: missed.side,
                    ..Row::default()
                }
            }
            Line::Dictation(dictation) => {
                let item = Item::Dictation(dictation.id);
                let no_words = dictation.text.trim().is_empty();
                Row {
                    id: item_row(item),
                    kind: Kind::Dictation,
                    last: true,
                    time: clock(dictation.started_at),
                    text: if no_words {
                        "No text was saved".into()
                    } else {
                        dictation.text.clone()
                    },
                    badge: badge(dictation.private, false, false),
                    tag: Tag::of(dictation.saved_as),
                    faint: no_words,
                    has_sound: !dictation.audio.is_empty(),
                    playing: self.playing == Some(item),
                    ..Row::default()
                }
            }
        }
    }

    /// Whose words a phrase of a call has.
    fn side(&self, phrase: &Phrase) -> Option<Side> {
        let on_day = self.call(phrase.conversation?)?;
        on_day.sides.get(&phrase.id.0).copied()
    }

    fn gap_row(&self, from: Moment, to: Option<Moment>, reason: Option<Reason>) -> Row {
        let begins = (from.date_naive() < self.day).then_some("Midnight");
        let ends = match to {
            Some(to) if to.date_naive() > self.day => Some("midnight"),
            None if !self.is_today() => Some("midnight"),
            None => Some("now"),
            Some(_) => None,
        };
        let time = match (begins, ends, to) {
            (None, None, Some(to)) => range(from, to),
            (begins, ends, to) => format!(
                "{} - {}",
                begins.map_or_else(|| clock(from), str::to_string),
                match (ends, to) {
                    (None, Some(to)) => clock(to),
                    (ends, _) => ends.unwrap_or("now").to_string(),
                }
            ),
        };
        Row {
            id: format!("g{}", from.timestamp_millis()),
            kind: Kind::Gap,
            last: true,
            time,
            text: format!("Not listening: {}", why(reason)),
            mark: gap_mark(reason),
            ..Row::default()
        }
    }

    fn found_row(&self, found: &Found) -> Row {
        let day = short_day(found.started_at.date_naive(), self.today());
        Row {
            id: item_row(found.item),
            kind: Kind::Found,
            last: true,
            time: format!("{day}, {}", clock(found.started_at)),
            text: found.text.clone(),
            badge: badge(found.private, false, false),
            ..Row::default()
        }
    }

    /// Whether there may be more than the Timeline shows yet: a sentence that
    /// is being said, or what is kept back until a call's question is answered.
    fn may_be_hearing(&self) -> bool {
        let closed = matches!(
            self.now.status,
            None | Some(
                Status::Off
                    | Status::Paused { .. }
                    | Status::Away(_)
                    | Status::Problem(Problem::NotHearing(_))
            )
        );
        let asks = self.now.question.as_ref();
        let call = self.call_question().is_some()
            || asks.is_some_and(|asked| matches!(asked.about, About::Call { .. }));
        // The status of a recorded call is the room's.
        let recorded = self.recording().is_some();
        !self.known || !closed || call || recorded || self.now.start == StartState::Opening
    }

    /// Listening could not start: what was heard before is on the disk, and
    /// nobody can look at it or delete it here.
    fn cannot_look(&self) -> bool {
        matches!(self.now.start, StartState::CannotStart(_))
    }

    /// "Delete the last 10 minutes?" has no Delete: there is nothing to
    /// delete, or it can't be reached.
    pub fn no_delete(&self) -> bool {
        self.last.is_some() && self.cannot_look() || self.nothing_to_delete()
    }

    /// "Delete the last 10 minutes?" has nothing to delete, for sure: it only
    /// says so.
    pub fn nothing_to_delete(&self) -> bool {
        let empty = self.last.as_ref().is_some_and(LastMinutes::is_empty);
        empty && !self.may_be_hearing() && !self.cannot_look()
    }

    /// What "Delete the last 10 minutes?" says. While the microphone is closed
    /// nobody must read that they are being heard right now.
    pub fn last_text(&self) -> String {
        let Some(last) = &self.last else {
            return String::new();
        };
        if self.cannot_look() {
            return "Listening couldn't start, so Scribe can't look at these minutes or delete them. \
                    Nothing is heard right now. Close this and choose Try again on the Timeline first."
                .into();
        }
        if self.nothing_to_delete() {
            return "Nothing to delete. Scribe is not listening.".into();
        }
        if last.sound && last.count() == (0, 0) && !self.may_be_hearing() {
            return format!(
                "{}: only sound without words. It goes from the Timeline.",
                last.when(self.zone)
            );
        }
        last.text(self.zone)
    }

    /// What the list says when it has no rows.
    pub fn empty_text(&self) -> Option<String> {
        if let Some(found) = &self.found {
            return found
                .is_empty()
                .then(|| format!("Nothing found for \"{}\".", shorten(&self.query, 40)));
        }
        if !self.loaded || !self.entries().is_empty() {
            return None;
        }
        Some(if let StartState::CannotStart(_) = self.now.start {
            "What was heard before is still on this PC. It shows up once listening starts.".into()
        } else if self.now.start == StartState::Opening {
            "Listening is starting. What was heard before shows up in a moment.".into()
        } else if !self.now.can_read {
            "Nothing here yet. What is said in the room shows up here once you set up listening."
                .into()
        } else if self.now.status.is_none() {
            // Only calls are recorded.
            match self.is_today() {
                true => "No call was recorded yet today.".into(),
                false => "No call was recorded on this day.".into(),
            }
        } else if self.is_today() {
            "Nothing was heard yet today.".into()
        } else {
            "Nothing was heard on this day.".into()
        })
    }

    /// What to do about a list that is empty because of a problem.
    pub fn empty_help(&self) -> Option<&'static str> {
        match self.now.start {
            StartState::CannotStart(why) if self.found.is_none() => Some(why.help()),
            _ => None,
        }
    }

    /// Opens the conversation a search led to, far enough to show the line.
    pub fn open_at(&mut self, item: Item) {
        let row = item_row(item);
        let place = self.entries().into_iter().find_map(|(_, entry)| {
            let Entry::Conversation(conversation, lines) = entry else {
                return None;
            };
            let at = lines
                .iter()
                .position(|line| self.line_row(*line).id == row)?;
            Some((conversation.id.0, at))
        });
        if let Some((conversation, at)) = place {
            let part = Part {
                to: (at + 1).div_ceil(SHOWN) * SHOWN,
                ..Part::FIRST
            };
            self.opened.insert(conversation, part);
        }
        self.reveal = Some(row);
    }

    // ---- the ticked phrases ----

    /// In the order they were said.
    pub fn ticked_items(&self) -> Vec<Item> {
        self.ticked_phrases().map(|p| Item::Phrase(p.id)).collect()
    }

    fn ticked_phrases(&self) -> impl Iterator<Item = &Phrase> {
        self.timeline
            .phrases
            .iter()
            .filter(|phrase| self.ticked.contains(&phrase.id.0))
    }

    /// "2 phrases", or "" with none ticked.
    pub fn ticked_text(&self) -> String {
        match self.ticked.len() {
            0 => String::new(),
            count => format_count(count as u64, "phrase"),
        }
    }

    // ---- the menus ----

    pub fn menu_items(&self) -> Vec<MenuItem> {
        match self.menu {
            None => Vec::new(),
            Some(MenuOf::Pause) => {
                let mut items = vec![
                    MenuItem::new(Choice::PauseFor(15), "Pause for 15 minutes"),
                    MenuItem::new(Choice::PauseFor(60), "Pause for 1 hour"),
                    MenuItem {
                        note: "Until everyone has said yes",
                        rule: true,
                        ..MenuItem::new(Choice::Guest, "Pause for a guest")
                    },
                ];
                // "Don't ask if I'm still here": only while Scribe asks.
                if self
                    .now
                    .shown
                    .as_ref()
                    .is_some_and(|shown| shown.asks_when_away)
                {
                    items.extend([
                        MenuItem {
                            choice: None,
                            text: "Don't ask if I'm still here",
                            note: "",
                            rule: true,
                            danger: false,
                        },
                        MenuItem::new(Choice::Stay(Stay::OneHour), "For 1 hour"),
                        MenuItem::new(Choice::Stay(Stay::TwoHours), "For 2 hours"),
                        MenuItem::new(Choice::Stay(Stay::UntilLocked), "Until I lock the PC"),
                    ]);
                }
                items
            }
            Some(MenuOf::Conversation(id)) => {
                let all = &self.timeline.conversations;
                let Some(at) = all.iter().position(|c| c.id == id) else {
                    return Vec::new();
                };
                let mut items = vec![
                    MenuItem::new(Choice::Note(id), "Make a note"),
                    MenuItem::new(Choice::Rename(id), "Rename"),
                ];
                // A call stays one conversation, and nothing joins it.
                let above = at.checked_sub(1).map(|above| all[above].id);
                let is_call = |id| self.call(id).is_some();
                if let Some(above) = above.filter(|above| !is_call(*above) && !is_call(id)) {
                    items.push(MenuItem::new(
                        Choice::Join(above, id),
                        "Join with the one above",
                    ));
                }
                let private = all[at].private;
                items.extend([
                    MenuItem::new(Choice::Export(id), "Export"),
                    MenuItem::new(Choice::Private(id, !private), private_text(private)),
                    MenuItem {
                        rule: true,
                        danger: true,
                        ..MenuItem::new(Choice::Delete(id), "Delete")
                    },
                ]);
                items
            }
            Some(MenuOf::Ticked) => {
                let private = self.ticked_phrases().all(|phrase| phrase.private);
                let mut items = vec![
                    MenuItem::new(Choice::ExportTicked, "Export"),
                    MenuItem::new(Choice::TickedPrivate(!private), private_text(private)),
                ];
                if let Some(phrase) = self.can_split() {
                    items.push(MenuItem::new(
                        Choice::Split(phrase),
                        "Split conversation here",
                    ));
                }
                items
            }
        }
    }

    /// The first ticked phrase, unless its conversation begins with it.
    fn can_split(&self) -> Option<PhraseId> {
        let first = self.ticked_phrases().next()?;
        let conversation = first.conversation?;
        let begins = self.conversation(conversation)?.started_at;
        let is_call = self.call(conversation).is_some();
        (first.started_at > begins && !is_call).then_some(first.id)
    }
}

fn private_text(private: bool) -> &'static str {
    if private {
        "Mark as not private"
    } else {
        "Mark as private"
    }
}

/// An offset, for the fixtures and the tests.
pub fn hours_west(hours: i32) -> FixedOffset {
    FixedOffset::west_opt(hours * 3600).expect("an offset")
}
