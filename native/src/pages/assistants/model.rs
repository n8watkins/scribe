//! What the Assistants page shows, with no toolkit in it: every sentence is
//! `docs/ASSISTANT-ACCESS.md`'s, section 7. No key and no setup text is ever
//! in here (`super::Made` holds them while the dialog is open).

use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, Utc};
use scribe_core::assistants::{Action, Assistant, Level};
use scribe_core::error::CommandError;

use super::engine::{Line, Listed, Undone, What};
use super::setup::Kind;
use crate::pages::history::model::{Confirm, Zone, format_count};

/// How many lines of the activity show first, and how many more each time.
pub const LINES: u32 = 50;

/// The options of a level's drop-down.
pub const LEVELS: [Level; 3] = [Level::Off, Level::Today, Level::Everything];

pub fn level_index(level: Level) -> usize {
    LEVELS.iter().position(|l| *l == level).unwrap_or(0)
}

pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

/// What the page's dialog is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Add,
    /// A new key for one that is waiting: Scribe keeps no key, so its setup
    /// text cannot be made a second time.
    NewKey {
        id: String,
        name: String,
    },
}

/// The page's own dialog: "Add an assistant", or a new key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub purpose: Purpose,
    pub kind: Kind,
    pub name: String,
    /// The name is the user's, so another kind leaves it.
    pub typed: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// The assistant whose key the dialog still holds.
    pub made: Option<String>,
    /// The setup text is on the clipboard.
    pub copied: bool,
}

/// A level that is asked about before it is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: String,
    pub name: String,
    pub what: What,
    /// The day of the oldest entry, when there is one.
    pub oldest: Option<NaiveDate>,
}

/// One assistant as the page draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantRow {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub status: String,
    pub dictations: usize,
    pub notes: usize,
    pub busy: bool,
}

/// One line of the activity as the page draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityRow {
    pub id: i64,
    /// The day, over its first line.
    pub day: String,
    pub time: String,
    pub text: String,
    /// The note's title, for the buttons' names.
    pub title: String,
    pub note_id: String,
    pub review: bool,
    pub undoing: bool,
    /// What became of an undo.
    pub result: String,
}

#[derive(Clone, Debug, Default)]
pub struct AssistantsModel {
    pub zone: Zone,
    /// `None` until the first read answered.
    pub listed: Option<Listed>,
    pub lines: u32,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub dialog: Option<Dialog>,
    pub ask: Option<Ask>,
    /// The assistants being disconnected.
    pub leaving: Vec<String>,
    /// The activity lines whose note is being removed.
    pub undoing: Vec<i64>,
    pub undone: Vec<(i64, Undone)>,
}

/// `at` on the page's clock.
fn local(zone: Zone, at: DateTime<Utc>) -> DateTime<FixedOffset> {
    match zone {
        Zone::Local => at.with_timezone(&Local).fixed_offset(),
        Zone::Fixed(offset) => at.with_timezone(&offset),
    }
}

/// `text` in at most `most` characters, so that what follows it stays seen.
pub fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.into();
    }
    let start: String = text.chars().take(most - 1).collect();
    format!("{}…", start.trim_end())
}

/// "Dec 3", with its year when that is not this one.
fn short_day(day: NaiveDate, today: NaiveDate) -> String {
    let form = if day.year() == today.year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    };
    day.format(form).to_string()
}

fn is_yesterday(day: NaiveDate, today: NaiveDate) -> bool {
    day.succ_opt() == Some(today)
}

/// A day inside a sentence.
fn day_words(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        "today".into()
    } else if is_yesterday(day, today) {
        "yesterday".into()
    } else {
        short_day(day, today)
    }
}

/// A day over its lines.
fn day_heading(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        "Today".into()
    } else if is_yesterday(day, today) {
        "Yesterday".into()
    } else {
        format!("{}, {}", day.format("%A"), short_day(day, today))
    }
}

/// How long ago `at` was. It is counted when the list is read, not by a
/// clock that would wake an idle app.
fn ago(at: DateTime<Utc>, now: DateTime<Utc>, zone: Zone) -> String {
    let passed = now - at;
    let (day, today) = (local(zone, at).date_naive(), local(zone, now).date_naive());
    if passed.num_minutes() < 1 {
        "just now".into()
    } else if passed.num_hours() < 1 {
        format!(
            "{} ago",
            format_count(passed.num_minutes().unsigned_abs(), "minute")
        )
    } else if day == today {
        format!(
            "{} ago",
            format_count(passed.num_hours().unsigned_abs(), "hour")
        )
    } else if is_yesterday(day, today) {
        "yesterday".into()
    } else {
        format!("on {}", short_day(day, today))
    }
}

/// What the assistant's row says after its name.
fn status(assistant: &Assistant, now: DateTime<Utc>, zone: Zone) -> String {
    match (assistant.first_seen_at, assistant.last_used_at) {
        (None, _) => "Waiting for its first start".into(),
        (Some(_), None) => "Connected - not used yet".into(),
        (Some(_), Some(used)) => format!("Connected - last used {}", ago(used, now, zone)),
    }
}

/// What a line of the activity says, on the day `done` it was done.
fn sentence(line: &Line, done: NaiveDate, today: NaiveDate) -> String {
    let activity = &line.activity;
    let name = shorten(&activity.assistant_name, 32);
    let read = |unit: &str| {
        let count = format_count(activity.entries.into(), unit);
        match activity.oldest_day {
            // One entry, or all of one day: "back to today" reads oddly.
            Some(day)
                if activity.entries == 1
                    || day == today
                    || (day == done && is_yesterday(day, today)) =>
            {
                format!("{name} read {count} from {}", day_words(day, today))
            }
            Some(day) => format!("{name} read {count}, back to {}", day_words(day, today)),
            None => format!("{name} read {count}"),
        }
    };
    match activity.action {
        Action::ReadDictations => read("dictation"),
        Action::ReadNotes => read("note"),
        Action::Suggested => format!(
            "{name} suggested {}",
            format_count(activity.entries.into(), "replacement")
        ),
        Action::SavedNote => match line.title.as_deref() {
            None | Some("") => format!("{name} saved a note"),
            Some(title) => format!("{name} saved a note: \"{title}\""),
        },
    }
}

fn undone_text(undone: Undone) -> &'static str {
    match undone {
        Undone::Removed => "Note removed.",
        Undone::BackedUp => {
            "Note removed. It was already backed up, so a copy stays in your GitHub history."
        }
        Undone::AlreadyGone => "This note was already deleted.",
    }
}

/// The question before Everything is stored.
pub fn everything_confirm(ask: &Ask, today: NaiveDate) -> Confirm {
    let what = match ask.what {
        What::Dictations => "dictations",
        What::Notes => "notes",
    };
    let back = match ask.oldest {
        Some(day) if day == today => ", for now only today's".into(),
        Some(day) => format!(", back to {}", day_words(day, today)),
        None => String::new(),
    };
    Confirm {
        title: format!("Let {} read everything?", shorten(&ask.name, 24)),
        message: format!("It can read all {what} Scribe still has{back}."),
        confirm: "Allow".into(),
    }
}

/// The question before an assistant is disconnected.
pub fn disconnect_confirm(name: &str) -> Confirm {
    Confirm {
        title: format!("Disconnect {}?", shorten(name, 30)),
        message: "It stops working at once. What it already read stays with it.".into(),
        confirm: "Disconnect".into(),
    }
}

impl AssistantsModel {
    pub fn new(zone: Zone) -> Self {
        Self {
            zone,
            lines: LINES,
            ..Self::default()
        }
    }

    /// The day `at` was on the page's clock.
    pub fn local_day(&self, at: DateTime<Utc>) -> NaiveDate {
        local(self.zone, at).date_naive()
    }

    /// Today, as of the last read.
    pub fn today(&self) -> NaiveDate {
        match &self.listed {
            Some(listed) => self.local_day(listed.now),
            None => self.zone.today(),
        }
    }

    pub fn assistant(&self, id: &str) -> Option<&Assistant> {
        let listed = self.listed.as_ref()?;
        listed.assistants.iter().find(|a| a.id == id)
    }

    fn assistant_mut(&mut self, id: &str) -> Option<&mut Assistant> {
        let listed = self.listed.as_mut()?;
        listed.assistants.iter_mut().find(|a| a.id == id)
    }

    /// Shows a level before the engine stored it; a refused one is read
    /// again. Whether that changes anything.
    pub fn set_level(&mut self, id: &str, what: What, level: Level) -> bool {
        let Some(assistant) = self.assistant_mut(id) else {
            return false;
        };
        let shown = match what {
            What::Dictations => &mut assistant.dictations,
            What::Notes => &mut assistant.notes,
        };
        std::mem::replace(shown, level) != level
    }

    pub fn rows(&self) -> Vec<AssistantRow> {
        let Some(listed) = &self.listed else {
            return Vec::new();
        };
        listed
            .assistants
            .iter()
            .map(|a| AssistantRow {
                id: a.id.clone(),
                name: a.name.clone(),
                connected: a.first_seen_at.is_some(),
                status: status(a, listed.now, self.zone),
                dictations: level_index(a.dictations),
                notes: level_index(a.notes),
                busy: self.leaving.contains(&a.id),
            })
            .collect()
    }

    pub fn activity(&self) -> Vec<ActivityRow> {
        let Some(listed) = &self.listed else {
            return Vec::new();
        };
        let today = self.today();
        let mut last = None;
        listed
            .activity
            .iter()
            .map(|line| {
                let activity = &line.activity;
                let at = local(self.zone, activity.at);
                let day = at.date_naive();
                let first = last.replace(day) != Some(day);
                ActivityRow {
                    id: activity.id,
                    day: if first {
                        day_heading(day, today)
                    } else {
                        String::new()
                    },
                    time: at.format("%-I:%M %p").to_string(),
                    text: sentence(line, day, today),
                    title: shorten(line.title.as_deref().unwrap_or_default(), 60),
                    // A note deleted in History leaves a plain line.
                    note_id: match line.title {
                        Some(_) => activity.note_id.clone().unwrap_or_default(),
                        None => String::new(),
                    },
                    review: activity.action == Action::Suggested,
                    undoing: self.undoing.contains(&activity.id),
                    result: self
                        .undone
                        .iter()
                        .find(|(id, _)| *id == activity.id)
                        .map(|(_, undone)| undone_text(*undone).to_string())
                        .unwrap_or_default(),
                }
            })
            .collect()
    }

    /// `kind`'s name, with a number when an assistant has it already.
    pub fn free_name(&self, kind: Kind) -> String {
        let name = kind.default_name();
        let taken = |name: &str| {
            self.listed.as_ref().is_some_and(|listed| {
                listed
                    .assistants
                    .iter()
                    .any(|a| a.name.eq_ignore_ascii_case(name))
            })
        };
        if name.is_empty() || !taken(name) {
            return name.into();
        }
        (2..)
            .map(|n| format!("{name} {n}"))
            .find(|name| !taken(name))
            .unwrap_or_default()
    }

    /// Opens the page's dialog. For a new key it starts at the likely kind,
    /// as Scribe does not store which one was chosen.
    pub fn open_dialog(&mut self, purpose: Purpose) {
        let (kind, name) = match &purpose {
            Purpose::Add => (Kind::default(), self.free_name(Kind::default())),
            Purpose::NewKey { name, .. } => (Kind::guess(name), name.clone()),
        };
        self.notice = None;
        self.dialog = Some(Dialog {
            purpose,
            kind,
            name,
            typed: false,
            busy: false,
            error: None,
            made: None,
            copied: false,
        });
    }

    pub fn choose_kind(&mut self, kind: Kind) {
        let name = self.free_name(kind);
        if let Some(dialog) = &mut self.dialog
            && !dialog.busy
            && dialog.made.is_none()
        {
            dialog.kind = kind;
            dialog.error = None;
            if dialog.purpose == Purpose::Add && !dialog.typed {
                dialog.name = name;
            }
        }
    }

    pub fn type_name(&mut self, name: &str) {
        if let Some(dialog) = &mut self.dialog {
            dialog.name = name.into();
            dialog.typed = !name.trim().is_empty();
            dialog.error = None;
        }
    }

    /// The assistant the dialog made a key for has said hello.
    pub fn dialog_connected(&self) -> bool {
        self.dialog
            .as_ref()
            .and_then(|dialog| dialog.made.as_deref())
            .and_then(|id| self.assistant(id))
            .is_some_and(|assistant| assistant.first_seen_at.is_some())
    }
}
