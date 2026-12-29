//! What the Assistants page asks of the engine: `scribe_core::assistants`
//! for the assistants themselves (it also opens the pipe, drops answers not
//! yet written and sends the events), the database for what is listed, and
//! the private clipboard for the setup text. [`CoreAssistants`] is the real
//! engine; a proof run gets `fixtures::FixtureAssistants`.

use chrono::{DateTime, Utc};
use scribe_core::{
    assistants::{self, Activity, Assistant, Level, NOTE_BACKUP_WAIT},
    core::Core,
    data_hygiene,
    error::CommandError,
    output,
    transcript::TranscriptSort,
};

use super::setup::{self, Kind};

/// What an assistant's level is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Dictations,
    Notes,
}

/// A line of the activity list, with the title its note has now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub activity: Activity,
    /// `None` when it saved no note, or the note is gone.
    pub title: Option<String>,
}

/// What the page shows, read in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// When it was read: "2 minutes ago" counts from here.
    pub now: DateTime<Utc>,
    /// The connected and the waiting ones, in the order they were added.
    pub assistants: Vec<Assistant>,
    /// Newest first.
    pub activity: Vec<Line>,
    /// The list goes on past the lines asked for.
    pub more: bool,
    /// Something else on this PC holds the name assistants reach this copy
    /// by, so none can connect.
    pub unreachable: bool,
}

/// How an undo ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undone {
    Removed,
    /// Removed here, but GitHub had it already.
    BackedUp,
    /// It was gone before.
    AlreadyGone,
}

/// The engine's calls behind the page. Every call blocks; the page runs
/// them on a thread of its own.
pub trait AssistantsEngine: Send + Sync + 'static {
    /// The list and the newest `lines` of the activity.
    fn read(&self, lines: u32) -> Result<Listed, CommandError>;
    /// When the oldest entry Scribe still has was made.
    fn oldest(&self, what: What) -> Result<Option<DateTime<Utc>>, CommandError>;
    /// Why no setup text for `kind` could work, asked before anything is
    /// added.
    fn can_set_up(&self, kind: Kind) -> Result<(), CommandError>;
    /// Adds one: its id and its key, which nobody can read again.
    fn add(&self, name: &str) -> Result<(String, String), CommandError>;
    fn new_key(&self, id: &str) -> Result<String, CommandError>;
    /// The setup text on the clipboard, out of the clipboard's history.
    fn copy_setup(&self, kind: Kind, key: &str) -> Result<(), CommandError>;
    /// Sets one level; the other stays what is stored.
    fn set_level(&self, id: &str, what: What, level: Level) -> Result<(), CommandError>;
    fn disconnect(&self, id: &str) -> Result<(), CommandError>;
    /// The note in the app that opens text files, as History opens one.
    fn open_note(&self, id: &str) -> Result<(), CommandError>;
    /// Deletes a note an assistant saved.
    fn undo_note(&self, id: &str) -> Result<Undone, CommandError>;
}

/// Whether a note saved at `saved_at` is in the GitHub backup. A saved note
/// waits [`NOTE_BACKUP_WAIT`]; `held` are the notes no backup has taken yet,
/// `synced` is when the last backup that worked ended.
fn backed_up(
    saved_at: DateTime<Utc>,
    held: &[DateTime<Utc>],
    synced: Option<DateTime<Utc>>,
) -> bool {
    let due = saved_at + NOTE_BACKUP_WAIT;
    !held.contains(&due) && synced.is_some_and(|synced| synced >= due)
}

/// A note's first line.
fn title(text: &str) -> String {
    text.trim().lines().next().unwrap_or_default().trim().into()
}

/// The real engine.
pub struct CoreAssistants {
    pub core: Core,
    /// The name assistants find this copy of Scribe by
    /// (`ShellState::assistant_copy`).
    pub copy: String,
}

impl CoreAssistants {
    fn setup_text(&self, kind: Kind, key: &str) -> Result<String, CommandError> {
        let program = std::env::current_exe()
            .ok()
            .map(|exe| exe.with_file_name(setup::PROGRAM))
            .filter(|program| program.is_file())
            .ok_or_else(|| {
                CommandError::new(
                    "assistant_program_missing",
                    format!(
                        "{} is missing from Scribe's folder. Install Scribe again, then try again.",
                        setup::PROGRAM
                    ),
                )
            })?;
        setup::text(kind, &program.to_string_lossy(), &self.copy, key).ok_or_else(|| {
            CommandError::new(
                "assistant_program_unreachable",
                "WSL can't start Scribe from a network folder. Install Scribe on this PC's own drive.",
            )
        })
    }
}

impl AssistantsEngine for CoreAssistants {
    fn read(&self, lines: u32) -> Result<Listed, CommandError> {
        let (assistants, activity, more) = {
            let db = self.core.backend().db()?;
            let mut assistants = db.assistants()?;
            assistants.retain(|assistant| assistant.disconnected_at.is_none());
            let mut activity = db.assistant_activity(lines.saturating_add(1))?;
            let more = activity.len() > lines as usize;
            activity.truncate(lines as usize);
            let mut listed = Vec::with_capacity(activity.len());
            for activity in activity {
                let note = match &activity.note_id {
                    Some(id) => db.get_transcript_by_id(id)?,
                    None => None,
                };
                listed.push(Line {
                    title: note.map(|note| title(&note.text)),
                    activity,
                });
            }
            (assistants, listed, more)
        };
        Ok(Listed {
            now: Utc::now(),
            // The pipe is Windows' own: elsewhere it is never open.
            unreachable: cfg!(windows)
                && !assistants.is_empty()
                && !self.core.assistants().is_open(),
            assistants,
            activity,
            more,
        })
    }

    fn oldest(&self, what: What) -> Result<Option<DateTime<Utc>>, CommandError> {
        let db = self.core.backend().db()?;
        let found = match what {
            What::Notes => {
                db.search_transcripts(None, true, None, None, TranscriptSort::OldestFirst, 1, 0)?
            }
            What::Dictations => {
                // Newest first, so the oldest is the last one.
                let all = db.search_dictation_transcripts(0, 0)?.total;
                db.search_dictation_transcripts(1, all.saturating_sub(1))?
            }
        };
        Ok(found.transcripts.first().map(|entry| entry.created_at))
    }

    fn can_set_up(&self, kind: Kind) -> Result<(), CommandError> {
        self.setup_text(kind, "").map(drop)
    }

    fn add(&self, name: &str) -> Result<(String, String), CommandError> {
        let (assistant, key) = assistants::add(&self.core, name, Utc::now())?;
        Ok((assistant.id, key))
    }

    fn new_key(&self, id: &str) -> Result<String, CommandError> {
        assistants::new_key(&self.core, id)
    }

    fn copy_setup(&self, kind: Kind, key: &str) -> Result<(), CommandError> {
        let text = self.setup_text(kind, key)?;
        output::set_private_clipboard_text(&text).map_err(|error| {
            // The engine's sentence is about a transcript.
            CommandError::new(
                error.code,
                "The setup could not be copied, because another program is using the clipboard. Try again.",
            )
        })
    }

    fn set_level(&self, id: &str, what: What, level: Level) -> Result<(), CommandError> {
        let stored = {
            let db = self.core.backend().db()?;
            db.assistants()?.into_iter().find(|a| a.id == id)
        };
        // One that is gone is refused with the engine's own words.
        let (dictations, notes) = stored.map_or((level, level), |a| (a.dictations, a.notes));
        match what {
            What::Dictations => assistants::set_levels(&self.core, id, level, notes),
            What::Notes => assistants::set_levels(&self.core, id, dictations, level),
        }
    }

    fn disconnect(&self, id: &str) -> Result<(), CommandError> {
        assistants::disconnect(&self.core, id, Utc::now())
    }

    fn open_note(&self, id: &str) -> Result<(), CommandError> {
        data_hygiene::open_transcript_externally(&self.core, id)
    }

    fn undo_note(&self, id: &str) -> Result<Undone, CommandError> {
        // Asked before the delete, which takes the note's own wait with it.
        let undone = {
            let db = self.core.backend().db()?;
            let Some(note) = db.get_transcript_by_id(id)? else {
                return Ok(Undone::AlreadyGone);
            };
            let synced = db
                .get_last_successful_github_sync()?
                .map(|sync| sync.completed_at);
            if backed_up(note.created_at, &db.held_backup_times()?, synced) {
                Undone::BackedUp
            } else {
                Undone::Removed
            }
        };
        data_hygiene::delete_transcript(self.core.backend(), id)?;
        Ok(undone)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;

    #[test]
    fn a_note_is_backed_up_once_a_backup_after_its_wait_took_it() {
        let saved = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let due = saved + NOTE_BACKUP_WAIT;
        let later = due + TimeDelta::minutes(1);
        // Still waiting, whatever ran.
        assert!(!backed_up(saved, &[due], Some(later)));
        // Taken by a backup that worked.
        assert!(backed_up(saved, &[], Some(due)));
        assert!(backed_up(saved, &[later], Some(later)));
        // Taken, but the last backup that worked is older: it failed since.
        assert!(!backed_up(saved, &[], Some(saved)));
        // No backup ever worked.
        assert!(!backed_up(saved, &[], None));
    }

    #[test]
    fn a_note_s_title_is_its_first_line() {
        assert_eq!(
            title("Site launch\n\nMonday, with the new form."),
            "Site launch"
        );
        assert_eq!(title("\n  Milk, eggs  \nand flour"), "Milk, eggs");
        assert_eq!(title(""), "");
    }
}
