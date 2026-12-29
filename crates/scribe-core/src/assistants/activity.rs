//! What the user learns of an assistant's calls: the lines of the activity
//! list, which are always kept, and Windows' notices, which "Notifications"
//! turns off. Neither ever holds search words or dictated text.

use chrono::{DateTime, NaiveDate, Utc};

use super::store::{Action, Activity, Assistant};
use crate::{core::Core, db::Database, error::CommandError, events::CoreEvent};

/// What a call leaves to do once the database is let go of.
#[derive(Default)]
pub(super) struct Afterwards {
    events: Vec<CoreEvent>,
    notice: Option<Notice>,
    backup_after: Option<DateTime<Utc>>,
}

struct Notice {
    title: String,
    body: &'static str,
}

impl Afterwards {
    pub fn event(&mut self, event: CoreEvent) {
        self.events.push(event);
    }

    pub fn back_up_at(&mut self, time: DateTime<Utc>) {
        self.backup_after = Some(time);
    }

    /// `what` it reads: dictations, notes, or both.
    pub fn say_it_reads(&mut self, assistant: &Assistant, what: &str) {
        self.notice = Some(Notice {
            title: format!("{} is reading your {what}", assistant.name),
            body: "See what it read in Scribe, under Assistants.",
        });
    }

    pub fn say_it_saved_a_note(&mut self, assistant: &Assistant) {
        self.notice = Some(Notice {
            title: format!("{} saved a note", assistant.name),
            body: "Open Scribe to read it or undo it.",
        });
    }

    /// `count` replacements that are new to the user.
    pub fn say_it_suggested(&mut self, assistant: &Assistant, count: u32) {
        let name = &assistant.name;
        self.notice = Some(if count == 1 {
            Notice {
                title: format!("{name} suggested 1 replacement"),
                body: "Nothing changes until you approve it in Scribe.",
            }
        } else {
            Notice {
                title: format!("{name} suggested {count} replacements"),
                body: "Nothing changes until you approve them in Scribe.",
            }
        });
    }

    pub fn run(self, core: &Core) {
        if let Some(time) = self.backup_after {
            core.note_sync().notify_at(time);
        }
        for event in self.events {
            core.emit(event);
        }
        if let Some(Notice { title, body }) = self.notice {
            if let Err(error) = core.host().notify(&title, body) {
                log::warn!("Could not show a notice about an assistant: {error}");
            }
        }
    }
}

/// Adds a line to the activity list and answers it for the interface.
pub(super) fn record(
    db: &Database,
    assistant: &Assistant,
    at: DateTime<Utc>,
    action: Action,
    entries: u32,
    oldest_day: Option<NaiveDate>,
    note_id: Option<&str>,
) -> Result<CoreEvent, CommandError> {
    let id = db.add_assistant_activity(&assistant.id, at, action, entries, oldest_day, note_id)?;
    Ok(CoreEvent::AssistantActivity(Activity {
        id,
        assistant_id: assistant.id.clone(),
        assistant_name: assistant.name.clone(),
        at,
        action,
        entries,
        oldest_day,
        note_id: note_id.map(str::to_string),
    }))
}
