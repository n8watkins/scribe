//! Assistants (Claude, Codex and others on this PC) that may use the
//! person's dictations and notes, each with a key and limits of its own. The
//! design is `docs/ASSISTANT-ACCESS.md`.
//!
//! To add, change or disconnect an assistant, use [`add`], [`set_levels`],
//! [`new_key`] and [`disconnect`], not the functions of `Database` under
//! them: these also open the pipe, drop the answers that are not yet written
//! and tell the interface. What assistants suggest is in [`suggestions`].

use std::sync::{Mutex, MutexGuard};

use chrono::{DateTime, Utc};

use crate::{
    core::{Core, CoreCell},
    db::Database,
    error::CommandError,
    events::CoreEvent,
};

mod access;
mod activity;
mod input;
mod pipe;
mod store;
pub mod suggestions;
#[cfg(test)]
mod tests;
mod tools;

pub use pipe::AssistantServer;
pub use store::{
    Access, Action, Activity, Assistant, Count, Entry, Kind, Level, Page, Position, SavedNote,
    Search, Stats, NOTE_BACKUP_WAIT, PAGE_CHARACTERS,
};
pub use tools::answer;

/// Adds an assistant and answers it with its key, which can't be read again.
/// With the first one, Scribe's pipe opens.
pub fn add(
    core: &Core,
    name: &str,
    now: DateTime<Utc>,
) -> Result<(Assistant, String), CommandError> {
    let added = core.backend().db()?.add_assistant(name, now)?;
    core.assistants().open_pipe(core);
    core.emit(CoreEvent::AssistantsChanged);
    Ok(added)
}

/// Sets what an assistant may read. An answer that is not yet written was
/// made with the levels before, so it is dropped.
pub fn set_levels(
    core: &Core,
    id: &str,
    dictations: Level,
    notes: Level,
) -> Result<(), CommandError> {
    change(core, id, |db| {
        db.set_assistant_levels(id, dictations, notes)
    })
}

/// Gives an assistant a new key. The one before stops working at once.
pub fn new_key(core: &Core, id: &str) -> Result<String, CommandError> {
    change(core, id, |db| db.new_assistant_key(id))
}

/// Ends an assistant's access for good, also for a call that is running.
pub fn disconnect(core: &Core, id: &str, now: DateTime<Utc>) -> Result<(), CommandError> {
    change(core, id, |db| db.disconnect_assistant(id, now))
}

fn change<T>(
    core: &Core,
    id: &str,
    change: impl FnOnce(&Database) -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    let changed = {
        let db = core.backend().db()?;
        let changed = change(&db)?;
        // Before the database is free, so no call can come in between.
        core.assistants().memory().drop_answers(id);
        changed
    };
    core.emit(CoreEvent::AssistantsChanged);
    Ok(changed)
}

/// The part of a running Scribe that assistants connect to
/// ([`Core::assistants`]).
#[derive(Default)]
pub struct Connections {
    memory: access::Memory,
    pipe: Mutex<Pipe>,
}

#[derive(Default)]
enum Pipe {
    /// [`Connections::start`] was not called: a shell without assistants.
    #[default]
    Unused,
    /// Not open: no assistant was ever added, or the name was taken. The
    /// next one that is added tries again.
    Closed {
        copy: String,
    },
    Open(AssistantServer),
    Stopped,
}

impl Connections {
    fn memory(&self) -> &access::Memory {
        &self.memory
    }

    fn pipe(&self) -> MutexGuard<'_, Pipe> {
        self.pipe
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Lets assistants connect to this copy of Scribe, once there is one.
    /// `copy` is the copy's `ThisCopy::single_copy_name`. It never fails:
    /// Scribe works without.
    pub fn start(&self, core: &Core, copy: &str) {
        {
            let mut pipe = self.pipe();
            if !matches!(*pipe, Pipe::Unused) {
                return;
            }
            *pipe = Pipe::Closed {
                copy: copy.to_string(),
            };
        }
        let any = core
            .backend()
            .db()
            .and_then(|db| Ok(!db.assistants()?.is_empty()));
        match any {
            Ok(true) => self.open_pipe(core),
            Ok(false) => {}
            Err(error) => log::warn!("Could not read the assistants: {}", error.message),
        }
    }

    fn open_pipe(&self, core: &Core) {
        let mut pipe = self.pipe();
        let Pipe::Closed { copy } = &*pipe else {
            return;
        };
        let cell = CoreCell::new();
        cell.fill(core);
        match AssistantServer::open(copy, cell) {
            Ok(Some(server)) => {
                log::info!("Assistants can connect to Scribe");
                *pipe = Pipe::Open(server);
            }
            // Not on this system.
            Ok(None) => {}
            Err(error) => log::warn!("Assistants can't connect to Scribe: {error}"),
        }
    }

    /// Whether assistants can reach this Scribe now.
    pub fn is_open(&self) -> bool {
        matches!(*self.pipe(), Pipe::Open(_))
    }

    /// Ends every connection and closes the pipe, for good.
    pub(crate) fn stop(&self) {
        let before = std::mem::replace(&mut *self.pipe(), Pipe::Stopped);
        if let Pipe::Open(server) = before {
            server.stop();
        }
    }
}
