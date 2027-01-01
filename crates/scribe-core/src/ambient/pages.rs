//! What the pages of all-day listening need from Scribe around its engine:
//! a note in History made from the Timeline, and the sound of a dictation on
//! it. Everything else they ask of the engine itself ([`super::Listening`]).
//!
//! A shell names the engine's types through here, so that it depends on this
//! crate alone.

use chrono::{DateTime, Duration, FixedOffset, Utc};
pub use scribe_ambient::{
    audio, store, About, Answer, Away, Day, Error, Heard, LetGo, Open, Problem, RecordedCall,
    Running, Status, Stay, Turned,
};

use super::folder;
use crate::{
    core::Core,
    error::CommandError,
    transcript::{Transcript, TranscriptOrigin},
};

/// The route that opens the question "Delete the last 10 minutes?": for the
/// key and the tray (`Host::open_dashboard`). A shell counts the minutes back
/// from the moment it is asked for this, not from when its window is up.
pub const DELETE_LAST_ROUTE: &str = "timeline/delete-last-minutes";

/// The route that opens the setup: for a press of the key that was on its way
/// while the setup was taken back.
pub const SET_UP_ROUTE: &str = "listening/setup";

/// Saves `text`, said at `said_at`, as a note in History and gives its id. It
/// stands there at the time it was said and follows the notes' timer like any
/// note; one from before that time began counts from now, or the timer would
/// take it at once. Blocks.
pub fn save_note(
    core: &Core,
    text: &str,
    said_at: DateTime<FixedOffset>,
) -> Result<String, CommandError> {
    let mut note = Transcript::new_last_buffer(text, None, None, None)
        .ok_or_else(|| CommandError::new("empty_note", "There are no words to make a note of."))?;
    note.is_note = true;
    note.origin = Some(TranscriptOrigin::Combined);
    {
        let db = core.backend().db()?;
        note.created_at = time_in_history(
            said_at.with_timezone(&Utc),
            note.created_at,
            db.get_settings()?.retention_windows().notes,
        );
        db.save_note_transcript(&note)?;
    }
    core.note_sync().notify();
    Ok(note.id)
}

/// `kept` is for how many days the timer keeps notes, if there is one.
fn time_in_history(said_at: DateTime<Utc>, now: DateTime<Utc>, kept: Option<u16>) -> DateTime<Utc> {
    match kept {
        Some(days) if said_at <= now - Duration::days(i64::from(days)) => now,
        _ => said_at.min(now),
    }
}

/// Listening's own sound of a dictation, its parts joined in order. `None`
/// when it has none any more. Blocks.
pub fn dictation_sound(
    core: &Core,
    dictation: &store::Dictation,
) -> Result<Option<audio::Sound>, CommandError> {
    let folder = folder(core.paths());
    let mut whole: Option<audio::Sound> = None;
    for part in &dictation.audio {
        let part = audio::read_phrase(&folder.join(part), audio::For::Playing)
            .map_err(|_| CommandError::new("listening_audio", "Its audio can't be read."))?;
        match &mut whole {
            None => whole = Some(part),
            Some(whole) => whole.samples.extend(part.samples),
        }
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::core::test_core::TestCore;

    fn at(day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap()
    }

    #[test]
    fn a_note_stands_at_the_time_it_was_said() {
        let now = at(28, 20);
        assert_eq!(time_in_history(at(3, 9), now, None), at(3, 9));
        assert_eq!(time_in_history(at(27, 9), now, Some(7)), at(27, 9));
        // The timer would have it at once.
        assert_eq!(time_in_history(at(3, 9), now, Some(7)), now);
        // The clock was set back since.
        assert_eq!(time_in_history(at(29, 9), now, None), now);
    }

    #[test]
    fn a_note_is_saved_in_history() {
        let test = TestCore::new();
        let core = &test.core;
        let said = (Utc::now() - Duration::hours(1))
            .with_timezone(&FixedOffset::west_opt(6 * 3600).unwrap());
        let id = save_note(core, "The soup needs salt.\nOr lemon.", said).unwrap();
        let db = core.backend().db().unwrap();
        let note = db.get_transcript_by_id(&id).unwrap().unwrap();
        assert!(note.is_note);
        assert_eq!(note.text, "The soup needs salt.\nOr lemon.");
        assert_eq!(note.origin, Some(TranscriptOrigin::Combined));
        assert_eq!(note.created_at, said);
        drop(db);
        assert_eq!(
            save_note(core, "  \n", said).unwrap_err().code,
            "empty_note"
        );
    }
}
