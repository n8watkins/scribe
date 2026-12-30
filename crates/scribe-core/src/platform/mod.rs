//! The operating-system layer. Everything Scribe does to other apps (reading
//! which window is in front, handing focus back, synthetic paste, copy and
//! typing, and borrowing the clipboard) goes through this module, so the rest
//! of the backend is the same on every system.
//!
//! Each system module exports the same set of functions:
//!
//! - Focus and identity: `foreground_window`, `foreground_target`,
//!   `paste_target_at_stop` (a [`StopTarget`]), `follow_foreground`,
//!   `is_own_window`, `is_console_window`, `is_terminal_window`,
//!   `belongs_to`, `runs_elevated_above_us`, `ensure_foreign_focus`,
//!   `paste_unavailable`, `prepare_paste`.
//! - Keystrokes: `paste_key_let_go`, `send_paste_shortcut`,
//!   `send_copy_shortcut`, `type_text_while`, `can_capture_selection`.
//!   Windows alone has `types_a_character` (what AltGr types on the user's
//!   keyboard layouts).
//! - Clipboard: `ClipboardSnapshot`, `try_save_clipboard_snapshot`,
//!   `restore_clipboard_if_unchanged`, `clipboard_sequence_number`,
//!   `set_private_clipboard_text`, `open_clipboard`, and `lend_clipboard_text`
//!   with its `ClipboardLoan` (the paste's borrow of the clipboard, which
//!   tells when the target has read it). Windows alone has
//!   `set_clipboard_file` (a file, as Explorer copies one); elsewhere
//!   [`can_copy_files`] says so.
//! - Audio: `audio_endpoint_ids_by_name`, `microphone_id` and
//!   `microphone_label` (which devices to offer and how to name them;
//!   recording itself is cross-platform through cpal).
//!
//! Windows alone has `ThisPc` and `TheseMicrophones` too, for all-day
//! listening: its lock, sleep and default microphone
//! (`crate::ambient::pc::Pc`), and which other apps have a microphone open
//! (`crate::ambient::calls::Microphones`).
//!
//! Linux adds the session plumbing (`init`, `note_window_focus`, the
//! Wayland portals); callers reach it under `cfg(target_os = "linux")`.
//!
//! An operation a system can't do yet returns a `CommandError` from
//! [`unsupported`], never a panic.

use crate::error::CommandError;

#[cfg(any(windows, test))]
mod file_drop;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use self::macos::*;

#[cfg(not(any(windows, target_os = "macos")))]
mod linux;
#[cfg(not(any(windows, target_os = "macos")))]
pub use self::linux::*;

mod stop_target;
pub use self::stop_target::*;

/// A top-level window, as the system identifies it (an HWND on Windows).
/// Zero means "no window".
pub type WindowId = isize;

/// The window the user stopped a dictation in. Held so the result is pasted
/// there, and only there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasteTarget {
    pub window: WindowId,
    pub process_id: u32,
}

/// What happened to the clipboard Scribe lent to a paste while it waited for
/// the target app to read it (`ClipboardLoan::wait_for_read`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoanOutcome {
    /// An app read the dictation: the paste has been consumed.
    Read,
    /// Nothing read it before the timeout: the app ignored the paste. The
    /// dictation is left on the clipboard, and there is no restore.
    NotRead,
    /// Another app, or the user, put something new on the clipboard first.
    /// A restore would overwrite that newer content, so there is none.
    Replaced,
    /// This system can't observe the read; a short fixed wait stood in.
    Unobserved,
    /// A file was read, but not by the app the paste is for as far as Windows
    /// tells (`ClipboardLoan::wait_for_file_read`).
    ReadByAnother,
}

/// The dictation lent to the clipboard for one paste, where the read can't
/// be observed (macOS and Linux for now): a short fixed wait stands in.
#[cfg(not(windows))]
pub struct ClipboardLoan;

/// Puts `text` on the clipboard privately for one paste.
#[cfg(not(windows))]
pub fn lend_clipboard_text(text: &str) -> Result<ClipboardLoan, CommandError> {
    crate::output::set_private_clipboard_text(text)?;
    Ok(ClipboardLoan)
}

/// Offers the file at `path` for one paste. Windows only
/// ([`can_copy_files`]).
#[cfg(not(windows))]
pub fn lend_clipboard_file(_path: &std::path::Path) -> Result<ClipboardLoan, CommandError> {
    Err(can_copy_files().unwrap_err())
}

/// The keys that are down. Only Windows can say; `None` elsewhere.
#[cfg(not(windows))]
pub fn keys_down() -> Option<crate::send_voice::Keys> {
    None
}

/// Waits, not for long, until no modifier key is held. Only Windows can tell.
#[cfg(not(windows))]
pub fn wait_for_modifier_release() {}

/// Whether a paste meant for `target` may go to `current`, another window: a
/// dialog of its on Windows. The other systems only tell apps apart, so there
/// any window of the same app counts. A process id of 0 means unknown and
/// never matches.
#[cfg(not(windows))]
pub fn belongs_to(current: PasteTarget, target: PasteTarget) -> bool {
    target.process_id != 0 && current.process_id == target.process_id
}

/// Whether the window is a terminal, where a line break can run a command.
#[cfg(not(windows))]
pub fn is_terminal_window(window: WindowId) -> bool {
    is_console_window(window)
}

/// Whether the paste shortcut can be sent now. Only Windows has to wait for a
/// held Paste last hotkey.
#[cfg(not(windows))]
pub fn paste_key_let_go() -> bool {
    true
}

/// Types `text` unless `stop` gives a reason not to, which is returned.
#[cfg(not(windows))]
pub fn type_text_while<T>(
    text: &str,
    stop: impl Fn() -> Option<T>,
) -> Result<Option<T>, CommandError> {
    if let Some(reason) = stop() {
        return Ok(Some(reason));
    }
    type_text(text).map(|()| None)
}

/// The user's clipboard, or an error when it can't be read and so could not
/// be put back. Only Windows can tell.
#[cfg(not(windows))]
pub fn try_save_clipboard_snapshot() -> Result<ClipboardSnapshot, CommandError> {
    Ok(save_clipboard_snapshot())
}

/// Puts `snapshot` back unless the clipboard has changed since `sequence`
/// ([`clipboard_sequence_number`]); returns whether it did.
#[cfg(not(windows))]
pub fn restore_clipboard_if_unchanged(
    snapshot: &ClipboardSnapshot,
    sequence: u32,
) -> Result<bool, CommandError> {
    if clipboard_sequence_number() != sequence {
        return Ok(false);
    }
    restore_clipboard_snapshot(snapshot).map(|()| true)
}

#[cfg(not(windows))]
impl ClipboardLoan {
    /// Nothing to note where the read can't be observed.
    pub fn keys_next(&self) {}

    /// The text is already an ordinary (private) clipboard item.
    pub fn leave(self) {}

    /// Gives the target app a moment to read the clipboard.
    pub fn wait_for_read(self, _timeout: std::time::Duration) -> LoanOutcome {
        std::thread::sleep(std::time::Duration::from_millis(180));
        LoanOutcome::Unobserved
    }

    /// No file is ever lent here ([`lend_clipboard_file`]).
    pub fn wait_for_file_read(self, _timeout: std::time::Duration) -> LoanOutcome {
        LoanOutcome::NotRead
    }
}

/// Which privacy switch stops Scribe from hearing the microphone. Only
/// Windows has one Scribe can read without asking for anything: `None`
/// (nothing known) here. macOS asks for its microphone permission when a
/// recording starts, and Linux has no such switch.
#[cfg(not(windows))]
pub fn microphone_privacy_block() -> Result<Option<crate::mic_check::MicOff>, String> {
    Ok(None)
}

/// Whether the capture endpoint is muted at the system level: `None` (not
/// known) outside Windows. A muted mic here still gets the digital-silence
/// check once recording starts (`crate::mic_check`).
#[cfg(not(windows))]
pub fn capture_endpoint_muted(
    _endpoint: crate::mic_check::CaptureEndpoint<'_>,
) -> Result<Option<bool>, String> {
    Ok(None)
}

/// The name a program gives itself in its file: `None` outside Windows.
#[cfg(not(windows))]
pub fn file_description(_program: &std::path::Path) -> Option<String> {
    None
}

/// The paste shortcut, as the user presses it here, for messages that ask
/// the user to paste themselves.
pub const PASTE_SHORTCUT: &str = if cfg!(target_os = "macos") {
    "Cmd+V"
} else {
    "Ctrl+V"
};

/// How a dictation reaches the app in front, for the Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InsertMethod {
    /// The system's own input APIs (Windows SendInput, macOS CGEvent).
    Native,
    /// XTEST keystrokes on X11.
    X11,
    /// The XDG RemoteDesktop portal on Wayland.
    Portal,
    /// Nothing can send keystrokes; dictations are copied.
    CopyOnly,
}

/// The insert method in effect for this session.
pub fn insert_method() -> InsertMethod {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        match self::linux::insert_method() {
            self::linux::InsertPath::X11 => InsertMethod::X11,
            self::linux::InsertPath::Portal => InsertMethod::Portal,
            self::linux::InsertPath::CopyOnly => InsertMethod::CopyOnly,
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        InsertMethod::Native
    }
}

/// Whether a file can be put on the clipboard for other apps to paste
/// (`set_clipboard_file`), asked before the file is made.
pub fn can_copy_files() -> Result<(), CommandError> {
    #[cfg(windows)]
    {
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(unsupported("file_clipboard_unsupported", "Copying a file"))
    }
}

/// See [`can_copy_files`].
#[cfg(not(windows))]
pub fn set_clipboard_file(_path: &std::path::Path) -> Result<(), CommandError> {
    can_copy_files()
}

/// The error for an operation this system doesn't support yet. `what` names
/// the feature in a few words, starting with a capital letter.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
pub(crate) fn unsupported(code: &str, what: &str) -> CommandError {
    CommandError::new(code, format!("{what} is not supported on this system yet."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn only_windows_copies_files() {
        let error = can_copy_files().unwrap_err();
        assert_eq!(error.code, "file_clipboard_unsupported");
        assert_eq!(
            error.message,
            "Copying a file is not supported on this system yet."
        );
        let path = std::path::Path::new("a.wav");
        assert!(set_clipboard_file(path).is_err());
    }

    #[test]
    fn unsupported_errors_say_what_is_missing() {
        let error = unsupported("paste_unsupported", "Pasting into other apps");
        assert_eq!(error.code, "paste_unsupported");
        assert_eq!(
            error.message,
            "Pasting into other apps is not supported on this system yet."
        );
    }
}
