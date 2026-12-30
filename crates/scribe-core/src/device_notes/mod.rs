//! Notes shared between the user's devices through their GitHub repository
//! (`docs/NOTE-SYNC.md`). Only the database part so far: nothing calls it yet.

mod store;

pub(crate) use store::{can_be_a_note_again, hide_device_notes, mark_note_deleted, Hide};
pub use store::{
    BroughtIn, DayToSend, FileHere, NotSent, NoteDevice, NotesToSend, UnsentNote, MAX_DEVICES,
    MAX_DEVICE_NOTES,
};
