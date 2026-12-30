//! "Make this a note" on a dictation and "Make this a dictation" on a note:
//! what the page asks before, and what it keeps of the row after. Not in the
//! Tauri app. No toolkit here, as in `model`.

use chrono::{DateTime, Utc};
use scribe_core::transcript::{KindChange, Transcript};

use super::model::{Confirm, HistoryModel, format_count, format_date};

/// The words of an entry's button.
pub fn label(entry: &Transcript) -> &'static str {
    if entry.is_note {
        "Make this a dictation"
    } else {
        "Make this a note"
    }
}

impl HistoryModel {
    /// What the button of this entry does: whether it makes it a note, and
    /// the question to ask before when something would be lost by it.
    pub fn ask_kind(&self, id: &str, now: DateTime<Utc>) -> Option<(bool, Option<Confirm>)> {
        let entry = self.transcript(id)?;
        let to_note = !entry.is_note;
        let change = KindChange::of(entry, &self.settings.keep, self.settings.backup);
        let question = (!change.is_nothing()).then(|| self.kind_question(to_note, &change, now));
        Some((to_note, question))
    }

    fn kind_question(&self, to_note: bool, change: &KindChange, now: DateTime<Utc>) -> Confirm {
        let keep = &self.settings.keep;
        let (one, others, text_days, audio_days) = if to_note {
            ("note", "notes", keep.notes, keep.note_audio)
        } else {
            (
                "dictation",
                "dictations",
                keep.dictations,
                keep.dictation_audio,
            )
        };
        let days = |window: Option<u16>| format_count(window.unwrap_or_default().into(), "day");
        let mut said = Vec::new();
        if let Some(at) = change.deleted {
            let rule = format!("Your {others} are deleted after {}", days(text_days));
            said.push(if at <= now {
                format!(
                    "{rule}, and this one is older: it goes the next time you dictate or Scribe starts."
                )
            } else {
                format!("{rule}, so this one goes on {}.", format_date(at, self.zone))
            });
        }
        if let Some(at) = change.audio_deleted {
            let rule = format!(
                "The audio of your {others} is deleted after {}",
                days(audio_days)
            );
            said.push(if at <= now {
                format!(
                    "{rule}, and this recording is older: it goes the next time you dictate or Scribe starts."
                )
            } else {
                format!(
                    "{rule}, so this recording goes on {}.",
                    format_date(at, self.zone)
                )
            });
        }
        if change.leaves_backup {
            said.push(format!(
                "It leaves your GitHub backup, which has no {others}."
            ));
        }
        Confirm {
            title: format!("Make this a {one}?"),
            message: said.join(" "),
            confirm: format!("Make it a {one}"),
        }
    }

    /// The entry `old` is of the other kind now, with the id `new`. It keeps
    /// its place in the list, open or ticked as it was, but not on Notes,
    /// which it leaves.
    pub fn kind_changed(&mut self, old: &str, new: &str) {
        if self.notes_only() {
            self.deselect(old);
            self.expanded.remove(old);
            return;
        }
        if old == new {
            return;
        }
        for id in self.selected.iter_mut().chain(&mut self.playing) {
            if id == old {
                *id = new.into();
            }
        }
        if self.expanded.remove(old) {
            self.expanded.insert(new.into());
        }
        if let Some(seen) = self.seen.remove(old) {
            self.seen.insert(new.into(), seen);
        }
    }
}
