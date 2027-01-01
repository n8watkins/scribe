//! The Timeline's copies of what the user deletes in History: which entries
//! have one, for the question there, and erasing them. What becomes of them
//! is the setting `delete_from_timeline_too`, which the page that deletes
//! goes by.
//!
//! Only a delete the user asked for, of entries of History, comes here.
//! Clearing History and its timers leave the Timeline alone. So does the
//! delete of anything that is no copy: a note made from a conversation goes
//! from History without the conversation.

use std::sync::Arc;

use super::{is_set_up, Running};
use crate::{core::Core, error::CommandError, settings::AppSettings};

/// An entry of History the Timeline has a copy of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    /// The entry's id in History.
    pub id: String,
    /// The copy has audio of its own, which stays when History's goes.
    pub has_audio: bool,
}

/// Which of these entries of History have a copy on the Timeline; none while
/// neither all-day listening nor asking about calls was ever turned on. An
/// error when that can't be read right now. Blocks.
pub fn copies(core: &Core, ids: &[String]) -> Result<Vec<Copied>, CommandError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let settings = core.backend().db()?.get_settings()?;
    let Some(engine) = engine(core, &settings)? else {
        return Ok(Vec::new());
    };
    let copies = engine.copies_of(ids).map_err(failed)?;
    Ok(copies
        .into_iter()
        .map(|copy| Copied {
            id: copy.history_id,
            has_audio: !copy.audio.is_empty(),
        })
        .collect())
}

/// Erases the Timeline's copies of these entries for good, text, search and
/// audio, after they were deleted in History; gives how many there were. The
/// copy of an entry that is still in History stays, so a delete that failed
/// there takes nothing here. After an error every copy is still there.
/// Blocks.
pub fn erase_copies(core: &Core, ids: &[String]) -> Result<usize, CommandError> {
    let (gone, settings) = {
        let db = core.backend().db()?;
        let mut gone = Vec::new();
        for id in ids {
            if db.get_transcript_by_id(id)?.is_none() {
                gone.push(id.clone());
            }
        }
        (gone, db.get_settings()?)
    };
    if gone.is_empty() {
        return Ok(0);
    }
    match engine(core, &settings)? {
        Some(engine) => engine.erase_copies_of(&gone).map_err(failed),
        None => Ok(0),
    }
}

/// The engine, or `None` when there is nothing it could have a copy of.
fn engine(core: &Core, settings: &AppSettings) -> Result<Option<Arc<Running>>, CommandError> {
    let listening = core.listening();
    if !is_set_up(settings) && !listening.may_have_calls(core) {
        return Ok(None);
    }
    listening.engine().map(Some).ok_or_else(|| {
        CommandError::new(
            "listening_not_open",
            "The Timeline is not open. Try again in a moment.",
        )
    })
}

fn failed(error: scribe_ambient::Error) -> CommandError {
    log::warn!("The Timeline's copies of History's entries: {error}");
    CommandError::new(
        "timeline_store",
        "The Timeline can't be read or changed right now. Try again.",
    )
}
