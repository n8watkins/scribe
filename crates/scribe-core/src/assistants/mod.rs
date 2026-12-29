//! Assistants (Claude, Codex and others on this PC) that may use the
//! person's dictations and notes, each with a key and limits of its own. The
//! design is `docs/ASSISTANT-ACCESS.md`.

mod store;

pub use store::{
    Access, Action, Activity, Assistant, Count, Entry, Kind, Level, Page, Position, SavedNote,
    Search, Stats, NOTE_BACKUP_WAIT, PAGE_CHARACTERS,
};
