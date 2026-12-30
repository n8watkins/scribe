use std::{
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub use crate::platform::{PasteTarget, StopTarget};
use crate::{
    app_state::{AppEvent, AppStateSnapshot, AppStatus},
    backend::BackendState,
    core::Core,
    db::transcript_audio_missing,
    dictation_state::emit_state_snapshot,
    error::CommandError,
    events::CoreEvent,
    host::Host,
    platform,
    send_voice::{NoVoice, VoiceSendEvent},
    settings::{AppSettings, OutputMode, PasteMethod},
    transcript::Transcript,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputAction {
    SaveOnly,
    CopyClipboard,
    Paste,
    CopyAndPaste,
    /// The recording, as a file ([`copy_transcript_audio`]).
    CopyAudio,
    /// The recording instead of the text, as a file ([`paste_voice`]).
    PasteAudio,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStatus {
    Completed,
    /// The transcript was pasted, but the user's previous clipboard text could
    /// not be put back afterwards (the borrow-and-restore default). The paste
    /// itself succeeded; only the restore step failed.
    ClipboardRestoreFailed,
    /// There was no paste: the window in front was not the one the user
    /// stopped the dictation in, Windows would have blocked it, or the app
    /// took no notice of it. The text was left on the clipboard for the user
    /// to paste themselves.
    PasteSkipped,
}

/// Why Scribe chose to leave the text on the clipboard instead of pasting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteBlock {
    /// The user moved to another window after stopping the dictation, while it
    /// finished transcribing.
    FocusChanged,
    /// The app in front runs as administrator. Windows silently drops input
    /// sent to it from a normal process (UIPI), so a paste would vanish.
    Elevated,
    /// The system can't send keystrokes to the app in front (a Wayland app
    /// on Linux). Holds the one-sentence reason.
    Unavailable(&'static str),
    /// No app was in front at the stop: the desktop or the taskbar was, or no
    /// window could be read even after the last word's grace
    /// ([`StopTarget::NotAnApp`], [`StopTarget::Unknown`]).
    NoApp,
    /// The paste was sent and no app read the text: a game, a window with no
    /// text box, a terminal that pastes with other keys.
    NotTaken,
    /// The Paste last hotkey was still held down
    /// ([`platform::paste_key_let_go`]).
    KeyHeld,
}

impl PasteBlock {
    fn message(self) -> String {
        let reason = match self {
            PasteBlock::FocusChanged => "You switched windows, so Scribe didn't paste.",
            PasteBlock::NoApp => "No app was in front when you stopped, so Scribe didn't paste.",
            PasteBlock::Elevated => {
                "That window runs as administrator, which blocks Scribe from pasting."
            }
            PasteBlock::Unavailable(reason) => reason,
            PasteBlock::NotTaken => "That app didn't take the paste.",
            PasteBlock::KeyHeld => "The paste hotkey was still held down, so Scribe didn't paste.",
        };
        format!(
            "{reason} Copied. Press {} to paste.",
            platform::PASTE_SHORTCUT
        )
    }
}

/// Decides whether pasting into the window in front is safe. `pinned` is
/// what the stop chose ([`paste_target_at_stop`]): an app, or no app (the
/// desktop, the taskbar, or nothing readable), which never pastes; `None`
/// when nothing was pinned at all (Paste last, Transform Selection), so there
/// is nothing to hold to. `current` is the window in front now (`None` when
/// it can't be read), and `current_elevated` says whether it runs at a higher
/// integrity level than Scribe. Another window of the same app is another
/// document or conversation and gets nothing; only one that `belongs_to` the
/// pinned window (a dialog of its, [`platform::belongs_to`]) counts as it.
/// Tabs and panes inside one window can't be told apart.
pub fn paste_block_reason(
    pinned: Option<StopTarget>,
    current: Option<PasteTarget>,
    belongs_to: impl Fn(PasteTarget, PasteTarget) -> bool,
    current_elevated: bool,
) -> Option<PasteBlock> {
    if let Some(block) = pinned.and_then(no_app_block) {
        return Some(block);
    }
    if current_elevated {
        return Some(PasteBlock::Elevated);
    }
    match (pinned, current) {
        // Nothing pinned, or a system that can't tell windows apart: nothing
        // to hold the paste to.
        (None | Some(StopTarget::Untracked), _) => None,
        (Some(StopTarget::App(pinned)), Some(current))
            if pinned.window == current.window || belongs_to(current, pinned) =>
        {
            None
        }
        (Some(_), _) => Some(PasteBlock::FocusChanged),
    }
}

/// The block for a stop that found no app to paste into, decided before the
/// focus guard: no window is brought forward for a paste that won't happen.
/// A system that can't tell windows apart (`StopTarget::Untracked`) has no
/// such block: its pastes go ahead unguarded, as they always did.
fn no_app_block(pinned: StopTarget) -> Option<PasteBlock> {
    match pinned {
        StopTarget::App(_) | StopTarget::Untracked => None,
        StopTarget::NotAnApp | StopTarget::Unknown => Some(PasteBlock::NoApp),
    }
}

/// Whether a paste goes ahead, with the focus guard between the checks that
/// need no window and the one that does: a system that can't paste at all
/// says so first (its reason is the true one, whatever the stop found, read
/// from what is already known), then a stop that found no app; only then is
/// the paste got ready (on Wayland the portal's permission dialog may show,
/// never for a paste that won't happen), a held Paste last hotkey waited for,
/// and the user's app brought forward and checked against the stop's target.
fn guarded_paste_block<S: OutputPlatform>(
    system: &S,
    pinned: Option<StopTarget>,
) -> Result<Option<PasteBlock>, CommandError> {
    if let Some(reason) = system.paste_unavailable() {
        return Ok(Some(PasteBlock::Unavailable(reason)));
    }
    if let Some(block) = pinned.and_then(no_app_block) {
        return Ok(Some(block));
    }
    if let Some(reason) = system.prepare_paste() {
        return Ok(Some(PasteBlock::Unavailable(reason)));
    }
    if !system.paste_key_let_go() {
        return Ok(Some(PasteBlock::KeyHeld));
    }
    system.ensure_foreign_focus()?;
    Ok(system.paste_block(pinned))
}

/// Where a dictation stopped now pastes (`platform::paste_target_at_stop`):
/// the app in front, or, when that is one of Scribe's own (a click can
/// activate the Tauri pill; the dashboard; the tray menu), the app the user
/// was in before it, the one the paste's focus guard brings back. The desktop
/// or the taskbar is no app, and so is a window that can't be read. Recorded
/// when a dictation stops, so the text goes to the app the user stopped in,
/// wherever they started.
pub fn paste_target_at_stop() -> StopTarget {
    platform::paste_target_at_stop()
}

/// Whether to skip the paste, checked after the focus guard so it sees the
/// window the keystrokes would really go to (`guarded_paste_block` has
/// already asked whether this system can paste at all).
fn paste_block(pinned: Option<StopTarget>) -> Option<PasteBlock> {
    let current = platform::foreground_target();
    let elevated = current
        .map(|target| platform::runs_elevated_above_us(target.process_id))
        .unwrap_or(false);
    paste_block_reason(pinned, current, platform::belongs_to, elevated)
}

/// What the output paths do to the system: the focus guard, the paste
/// check, keystrokes, and the clipboard. The paths take it as a parameter so
/// a test can run them without typing into, pasting into or overwriting the
/// clipboard of the machine it runs on; the app always passes
/// [`SystemOutput`]. It holds no lock, and the paths never call it while
/// holding an engine lock.
trait OutputPlatform {
    /// The user's clipboard, saved before a paste borrows it.
    type Snapshot;
    /// The transcript lent to the clipboard for one paste.
    type Loan;

    fn paste_unavailable(&self) -> Option<&'static str>;
    fn prepare_paste(&self) -> Option<&'static str>;
    fn paste_key_let_go(&self) -> bool;
    fn ensure_foreign_focus(&self) -> Result<(), CommandError>;
    fn window_in_front(&self) -> Option<PasteTarget>;
    /// Whether the window in front is a terminal, where a line break can run
    /// what was pasted or typed before it, and which has no use for a file.
    fn terminal_in_front(&self) -> bool;
    fn paste_block(&self, pinned: Option<StopTarget>) -> Option<PasteBlock>;
    /// Types the text, checking [`Self::paste_block`] right before each burst
    /// of keys; returns the block that ended it.
    fn type_text(
        &self,
        text: &str,
        hold_to: Option<StopTarget>,
    ) -> Result<Option<PasteBlock>, CommandError>;
    fn set_private_clipboard_text(&self, text: &str) -> Result<(), CommandError>;
    fn set_clipboard_text(&self, text: &str) -> Result<(), CommandError>;
    /// Whether this system can copy a file at all.
    fn can_copy_files(&self) -> Result<(), CommandError>;
    fn set_clipboard_file(&self, path: &Path) -> Result<(), CommandError>;
    fn send_paste_shortcut(&self) -> Result<(), CommandError>;
    fn save_clipboard_snapshot(&self) -> Result<Self::Snapshot, CommandError>;
    fn lend_clipboard_text(&self, text: &str) -> Result<Self::Loan, CommandError>;
    fn lend_clipboard_file(&self, path: &Path) -> Result<Self::Loan, CommandError>;
    /// Waits, not for long, until no modifier key is held.
    fn wait_for_modifier_release(&self);
    /// The paste keystroke is next: reads from now on can be the paste.
    fn keys_next(&self, loan: &Self::Loan);
    fn wait_for_read(&self, loan: Self::Loan, timeout: Duration) -> platform::LoanOutcome;
    fn wait_for_file_read(&self, loan: Self::Loan, timeout: Duration) -> platform::LoanOutcome;
    /// Leaves the lent text on the clipboard for the user.
    fn leave_lent_text(&self, loan: Self::Loan);
    fn restore_clipboard_snapshot(&self, snapshot: &Self::Snapshot) -> Result<(), CommandError>;
    /// The clipboard's change counter: it moves on every write by any app.
    fn clipboard_changes(&self) -> u32;
}

/// The real system.
struct SystemOutput;

impl OutputPlatform for SystemOutput {
    type Snapshot = platform::ClipboardSnapshot;
    type Loan = platform::ClipboardLoan;

    fn paste_unavailable(&self) -> Option<&'static str> {
        platform::paste_unavailable()
    }

    fn prepare_paste(&self) -> Option<&'static str> {
        platform::prepare_paste()
    }

    fn paste_key_let_go(&self) -> bool {
        platform::paste_key_let_go()
    }

    fn ensure_foreign_focus(&self) -> Result<(), CommandError> {
        platform::ensure_foreign_focus()
    }

    fn window_in_front(&self) -> Option<PasteTarget> {
        platform::foreground_target()
    }

    fn terminal_in_front(&self) -> bool {
        platform::is_terminal_window(platform::foreground_window())
    }

    fn paste_block(&self, pinned: Option<StopTarget>) -> Option<PasteBlock> {
        paste_block(pinned)
    }

    fn type_text(
        &self,
        text: &str,
        hold_to: Option<StopTarget>,
    ) -> Result<Option<PasteBlock>, CommandError> {
        platform::type_text_while(text, || paste_block(hold_to))
    }

    fn set_private_clipboard_text(&self, text: &str) -> Result<(), CommandError> {
        set_private_clipboard_text(text)
    }

    fn set_clipboard_text(&self, text: &str) -> Result<(), CommandError> {
        set_clipboard_text(text)
    }

    fn can_copy_files(&self) -> Result<(), CommandError> {
        platform::can_copy_files()
    }

    fn set_clipboard_file(&self, path: &Path) -> Result<(), CommandError> {
        platform::set_clipboard_file(path)
    }

    fn send_paste_shortcut(&self) -> Result<(), CommandError> {
        platform::send_paste_shortcut()
    }

    fn save_clipboard_snapshot(&self) -> Result<Self::Snapshot, CommandError> {
        platform::try_save_clipboard_snapshot()
    }

    fn lend_clipboard_text(&self, text: &str) -> Result<Self::Loan, CommandError> {
        platform::lend_clipboard_text(text)
    }

    fn lend_clipboard_file(&self, path: &Path) -> Result<Self::Loan, CommandError> {
        platform::lend_clipboard_file(path)
    }

    fn wait_for_modifier_release(&self) {
        platform::wait_for_modifier_release();
    }

    fn keys_next(&self, loan: &Self::Loan) {
        loan.keys_next();
    }

    fn wait_for_read(&self, loan: Self::Loan, timeout: Duration) -> platform::LoanOutcome {
        loan.wait_for_read(timeout)
    }

    fn wait_for_file_read(&self, loan: Self::Loan, timeout: Duration) -> platform::LoanOutcome {
        loan.wait_for_file_read(timeout)
    }

    fn leave_lent_text(&self, loan: Self::Loan) {
        loan.leave();
    }

    fn restore_clipboard_snapshot(&self, snapshot: &Self::Snapshot) -> Result<(), CommandError> {
        // What the user copies while the restore waits for the clipboard is
        // newer than the snapshot, and stays.
        platform::restore_clipboard_if_unchanged(snapshot, self.clipboard_changes()).map(|_| ())
    }

    fn clipboard_changes(&self) -> u32 {
        platform::clipboard_sequence_number()
    }
}

/// Honest description of what each output path did to the system clipboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardPreservation {
    /// The system clipboard was never read or written (the opt-in
    /// keystroke insert).
    Untouched,
    /// The transcript was briefly placed on the clipboard to send Ctrl+V, then
    /// the user's previous clipboard text was restored (the default paste).
    RestoredAfterPaste,
    /// The transcript was placed on the clipboard to paste, but the previous
    /// clipboard text could not be restored afterwards, so the transcript (or
    /// the recording lent for a voice) is still on the clipboard.
    RestoreFailed,
    /// The transcript was placed on the system clipboard and left there on
    /// purpose (the Copy and Copy + Paste output modes, and Copy audio, which
    /// leaves its recording).
    ReplacedWithTranscript,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputResult {
    pub transcript_id: String,
    pub action: OutputAction,
    pub status: OutputStatus,
    pub output_mode: OutputMode,
    pub paste_method: Option<PasteMethod>,
    pub copied: bool,
    pub pasted: bool,
    pub clipboard_restored: Option<bool>,
    pub clipboard_preservation: ClipboardPreservation,
    pub clipboard_restore_error: Option<String>,
    pub message: String,
}

/// The recording of a dictation the person asked to send as voice
/// (`send_voice`).
#[derive(Debug, Clone, Copy)]
pub enum Voice<'a> {
    Recording(&'a Path),
    /// "Save audio clips" is off: there is none to send.
    NotKept,
    /// It is not there any more, or never was ([`NoVoice::Gone`]).
    Gone,
}

/// The user's clipboard, which Scribe still has to put back: it tried after a
/// voice that was not sent, and failed ([`put_back`]). The text that follows
/// tries again.
struct Owed<Snapshot> {
    snapshot: Snapshot,
    /// The change counter while the clipboard holds only what Scribe left.
    changes: u32,
}

impl<Snapshot> Owed<Snapshot> {
    /// Nothing newer is on the clipboard, which would be the user's to keep.
    fn stands(&self, system: &impl OutputPlatform) -> bool {
        system.clipboard_changes() == self.changes
    }
}

/// Puts the user's clipboard back after a voice that was not sent. Returns
/// what is owed when that fails.
fn put_back<S: OutputPlatform>(system: &S, snapshot: S::Snapshot) -> Option<Owed<S::Snapshot>> {
    let before = system.clipboard_changes();
    let error = system.restore_clipboard_snapshot(&snapshot).err()?;
    log::warn!(
        "Could not restore the clipboard after an unsent voice ({}): {}",
        error.code,
        error.message
    );
    // A change during the try is another program's, and newer; except with
    // this error, which comes after the restore itself cleared the clipboard.
    let changes = if error.code == "clipboard_set_failed" {
        system.clipboard_changes()
    } else {
        before
    };
    Some(Owed { snapshot, changes })
}

/// Puts back what is still `owed` after the text went out: nothing when the
/// text's own paste did it, or when something newer is on the clipboard.
/// Returns the text's `result`, which says so when this fails too.
fn put_back_owed<S: OutputPlatform>(
    system: &S,
    owed: Option<Owed<S::Snapshot>>,
    result: Result<OutputResult, CommandError>,
) -> Result<OutputResult, CommandError> {
    let Some(owed) = owed.filter(|owed| owed.stands(system)) else {
        return result;
    };
    let Err(error) = system.restore_clipboard_snapshot(&owed.snapshot) else {
        return result;
    };
    log::warn!(
        "Could not restore the clipboard after the text either ({}): {}",
        error.code,
        error.message
    );
    // Only typing sends text without the clipboard.
    result.map(|typed| OutputResult {
        status: OutputStatus::ClipboardRestoreFailed,
        clipboard_restored: Some(false),
        clipboard_preservation: ClipboardPreservation::RestoreFailed,
        clipboard_restore_error: Some(error.message),
        message: "Typed the text, but couldn't restore your previous clipboard.".to_string(),
        ..typed
    })
}

/// Outputs a finished dictation the way the settings say (save only, paste,
/// copy, or copy and paste). With `voice`, a paste sends the recording as a
/// file, and the text as usual when that can't be done.
pub fn handle_transcription_output(
    core: &Core,
    transcript: &Transcript,
    settings: &AppSettings,
    voice: Option<Voice>,
) -> Result<Option<OutputResult>, CommandError> {
    // The end-to-end tests switch apps at this point, after the stop and
    // before the paste (`test_audio::wait_at_paste_gate`).
    #[cfg(feature = "e2e-audio")]
    crate::test_audio::wait_at_paste_gate();
    output_in(core, &SystemOutput, transcript, settings, voice)
}

/// [`output_in`] for a dictation that goes out as text.
#[cfg(test)]
fn handle_transcription_output_in(
    core: &Core,
    system: &impl OutputPlatform,
    transcript: &Transcript,
    settings: &AppSettings,
) -> Result<Option<OutputResult>, CommandError> {
    output_in(core, system, transcript, settings, None)
}

fn output_in(
    core: &Core,
    system: &impl OutputPlatform,
    transcript: &Transcript,
    settings: &AppSettings,
    voice: Option<Voice>,
) -> Result<Option<OutputResult>, CommandError> {
    // Taken whatever the output mode, so a stale target never carries over
    // to a later dictation.
    let pinned = core.backend().take_paste_target();
    let pastes = matches!(
        settings.output_mode,
        OutputMode::AutoPaste | OutputMode::CopyAndPaste
    );
    let mut owed = None;
    if let Some(voice) = voice.filter(|_| pastes) {
        match paste_voice(core, system, transcript, settings, voice, pinned, &mut owed) {
            Ok(result) => return Ok(Some(result)),
            Err(why) => tell_text_instead(core.host().as_ref(), transcript, settings, why),
        }
    }
    let result = match settings.output_mode {
        OutputMode::SaveOnly => return Ok(None),
        OutputMode::AutoPaste => paste_transcript_text(
            core,
            system,
            transcript,
            settings.paste_method.clone(),
            pinned,
            owed,
            true,
        ),
        OutputMode::CopyClipboard => copy_transcript_text(
            core.host().as_ref(),
            system,
            transcript,
            OutputMode::CopyClipboard,
            true,
        ),
        // The text stays on the clipboard here, so nothing is owed any more
        // unless copying it failed.
        OutputMode::CopyAndPaste => put_back_owed(
            system,
            owed,
            copy_and_paste_transcript_text(core, system, transcript, pinned, true),
        ),
    };

    result.map(Some)
}

/// Pastes the dictation's recording as a file, named after its first words
/// ([`crate::voice_files`]), and puts the user's clipboard back.
///
/// `Err` when the app in front did not take it, as far as Scribe can tell; the
/// caller then sends the text, so the words always arrive. It holds why, or
/// nothing when no paste can go ahead at all (another window, an administrator's,
/// a held hotkey, keys that can't be sent): the text meets the same and says so
/// itself. What the user had copied is then in `owed` when it could not be put
/// back.
fn paste_voice<S: OutputPlatform>(
    core: &Core,
    system: &S,
    transcript: &Transcript,
    settings: &AppSettings,
    voice: Voice,
    pinned: Option<StopTarget>,
    owed: &mut Option<Owed<S::Snapshot>>,
) -> Result<OutputResult, Option<NoVoice>> {
    let failed = |why: Option<NoVoice>, error: CommandError| {
        log::warn!(
            "The voice of transcript {} could not be sent ({}): {}",
            transcript.id,
            error.code,
            error.message
        );
        why
    };
    let no_file = |error| failed(Some(NoVoice::Failed), error);
    let no_clipboard = |error| failed(Some(NoVoice::ClipboardInUse), error);
    let recording = match voice {
        Voice::Recording(recording) => recording,
        Voice::NotKept => return Err(Some(NoVoice::NotKept)),
        Voice::Gone => return Err(Some(NoVoice::Gone)),
    };
    system.can_copy_files().map_err(no_file)?;

    let host = core.host().as_ref();
    let _state_guard = PasteStateGuard::start(core.backend(), |snapshot| {
        emit_state_snapshot(core, snapshot)
    });
    // The Shift that asked for it may still be down, and Ctrl+Shift+V is
    // another paste. What stays down is lifted for the keys.
    system.wait_for_modifier_release();
    if !matches!(guarded_paste_block(system, pinned), Ok(None)) {
        return Err(None);
    }
    if system.terminal_in_front() {
        return Err(Some(NoVoice::Terminal));
    }
    let hold_to = pinned.or_else(|| system.window_in_front().map(StopTarget::App));

    // Until the dictation is saved its recording is still where it was made.
    let entry = Transcript {
        audio_path: Some(recording.to_string_lossy().into_owned()),
        ..transcript.clone()
    };
    let file = crate::voice_files::make(core.backend().dirs(), &entry).map_err(no_file)?;
    let bytes = std::fs::metadata(&file).map_or(0, |about| about.len());

    // Taken only when it can be put back.
    let snapshot = system.save_clipboard_snapshot().map_err(no_clipboard)?;
    let changes = system.clipboard_changes();
    let loan = match system.lend_clipboard_file(&file) {
        Ok(loan) => loan,
        Err(error) => {
            // Unchanged when another program had the clipboard: nothing was
            // taken, so there is nothing to put back.
            if system.clipboard_changes() != changes {
                *owed = put_back(system, snapshot);
            }
            return Err(no_clipboard(error));
        }
    };
    emit_output_started(
        host,
        transcript,
        OutputAction::PasteAudio,
        &settings.output_mode,
        Some(&PasteMethod::ClipboardPaste),
    );
    // Let the clipboard write settle before the paste reads it.
    thread::sleep(Duration::from_millis(60));
    if system.paste_block(hold_to).is_some() {
        *owed = put_back(system, snapshot);
        return Err(None);
    }
    system.keys_next(&loan);
    if let Err(error) = system.send_paste_shortcut() {
        // Ends the loan: a file still handed out would count as a change.
        // What the user copied meanwhile stays.
        let outcome = system.wait_for_file_read(loan, Duration::ZERO);
        if outcome != platform::LoanOutcome::Replaced {
            *owed = put_back(system, snapshot);
        }
        return Err(failed(None, error));
    }
    let outcome = system.wait_for_file_read(loan, PASTE_READ_TIMEOUT);
    match outcome {
        platform::LoanOutcome::Read => {}
        platform::LoanOutcome::NotRead => {
            *owed = put_back(system, snapshot);
            return Err(Some(NoVoice::NotTaken));
        }
        // What the user copied meanwhile stays.
        platform::LoanOutcome::Replaced => return Err(Some(NoVoice::Unsure)),
        platform::LoanOutcome::ReadByAnother | platform::LoanOutcome::Unobserved => {
            *owed = put_back(system, snapshot);
            return Err(Some(NoVoice::Unsure));
        }
    }

    let mut result = restore_result(transcript, settings.output_mode.clone(), outcome, || {
        system.restore_clipboard_snapshot(&snapshot)
    });
    result.action = OutputAction::PasteAudio;
    result.message = if result.status == OutputStatus::Completed {
        "Sent your audio and restored your clipboard."
    } else {
        "Sent your audio, but couldn't restore your previous clipboard."
    }
    .to_string();
    host.emit(CoreEvent::VoiceSend(VoiceSendEvent::Sent {
        transcript_id: transcript.id.clone(),
        duration_ms: transcript.duration_ms.unwrap_or(0).into(),
        bytes,
    }));
    emit_output_completed(host, &result);
    Ok(result)
}

/// Says that the text goes out in place of the voice, and why: on the pill,
/// or in a notification when the pill is switched off. The text is next.
fn tell_text_instead(
    host: &dyn Host,
    transcript: &Transcript,
    settings: &AppSettings,
    why: Option<NoVoice>,
) {
    log::info!(
        "Transcript {} goes out as text, not as voice: {why:?}",
        transcript.id
    );
    let Some(why) = why else { return };
    host.emit(CoreEvent::VoiceSend(VoiceSendEvent::TextInstead {
        transcript_id: transcript.id.clone(),
        why,
    }));
    if !settings.show_floating_pill {
        notify(host, "Scribe couldn't send your audio", why.message());
    }
}

/// Pastes arbitrary `text` into the focused app, replacing any active
/// selection. Reuses the full dictation paste path (foreign-focus guard,
/// borrow-the-clipboard, modifier release, atomic Ctrl+V, then restore), so the
/// text lands the same way a dictation would. Used by the selected-text
/// transform to drop the rewritten text over the original selection.
///
/// The text is wrapped in an ephemeral, never-persisted `Transcript` purely to
/// reuse `paste_transcript_text`; nothing is saved to history. Output events
/// (`scribe:output-*`) are suppressed because this is not a dictation.
/// `source` is the window the selection came from, the only one to paste into.
pub fn paste_text(
    core: &Core,
    text: &str,
    source: Option<PasteTarget>,
) -> Result<OutputResult, CommandError> {
    paste_text_in(core, &SystemOutput, text, source)
}

fn paste_text_in(
    core: &Core,
    system: &impl OutputPlatform,
    text: &str,
    source: Option<PasteTarget>,
) -> Result<OutputResult, CommandError> {
    let transcript = Transcript::new_last_buffer(text, None, None, None).ok_or_else(|| {
        CommandError::new(
            "transform_result_empty",
            "The transform produced no text to paste.",
        )
    })?;
    let paste_method = core
        .backend()
        .db()
        .and_then(|db| db.get_settings())
        .map(|settings| settings.paste_method)
        .unwrap_or(PasteMethod::ClipboardPaste);

    paste_transcript_text(
        core,
        system,
        &transcript,
        paste_method,
        source.map(StopTarget::App),
        None,
        false,
    )
}

/// Pastes the Last Transcript Buffer.
pub fn paste_last_transcript(core: &Core) -> Result<OutputResult, CommandError> {
    paste_last_in(core, &SystemOutput)
}

fn paste_last_in(core: &Core, system: &impl OutputPlatform) -> Result<OutputResult, CommandError> {
    let state = core.backend();
    let transcript = state.last_transcript()?.ok_or_else(no_last_transcript)?;
    let paste_method = state.db()?.get_settings()?.paste_method;

    paste_transcript_text(core, system, &transcript, paste_method, None, None, true)
}

/// Pastes the recording of the last thing recorded as a file, however it went
/// out the first time: as text, as audio or as a note. The text goes out
/// instead when the recording can't, and Scribe says why, as with A during a
/// dictation ([`crate::send_voice`]).
pub fn paste_last_audio(core: &Core) -> Result<OutputResult, CommandError> {
    paste_last_audio_in(core, &SystemOutput)
}

fn paste_last_audio_in(
    core: &Core,
    system: &impl OutputPlatform,
) -> Result<OutputResult, CommandError> {
    let state = core.backend();
    let last = state.last_recorded()?.ok_or_else(|| {
        CommandError::new(
            "last_recording_missing",
            "There is no recording to paste yet.",
        )
    })?;
    let settings = state.db()?.get_settings()?;
    let recording = last
        .audio_path
        .as_deref()
        .map(Path::new)
        .filter(|path| path.is_file());
    let voice = match recording {
        Some(recording) => Voice::Recording(recording),
        None if settings.save_audio_clips => Voice::Gone,
        None => Voice::NotKept,
    };
    let mut owed = None;
    match paste_voice(core, system, &last, &settings, voice, None, &mut owed) {
        Ok(result) => return Ok(result),
        Err(why) => tell_text_instead(core.host().as_ref(), &last, &settings, why),
    }
    paste_transcript_text(
        core,
        system,
        &last,
        settings.paste_method.clone(),
        None,
        owed,
        true,
    )
}

/// Pastes the newest note taken on this PC, as text.
pub fn paste_last_note(core: &Core) -> Result<OutputResult, CommandError> {
    paste_last_note_in(core, &SystemOutput)
}

fn paste_last_note_in(
    core: &Core,
    system: &impl OutputPlatform,
) -> Result<OutputResult, CommandError> {
    let state = core.backend();
    let note = state
        .last_note()?
        .ok_or_else(|| CommandError::new("last_note_missing", "There is no note to paste yet."))?;
    let paste_method = state.db()?.get_settings()?.paste_method;

    paste_transcript_text(core, system, &note, paste_method, None, None, true)
}

/// Copies the Last Transcript Buffer to the clipboard.
pub fn copy_last_transcript(core: &Core) -> Result<OutputResult, CommandError> {
    copy_last(core.backend(), core.host().as_ref(), &SystemOutput)
}

fn copy_last(
    state: &BackendState,
    host: &dyn Host,
    system: &impl OutputPlatform,
) -> Result<OutputResult, CommandError> {
    let transcript = state.last_transcript()?.ok_or_else(no_last_transcript)?;

    copy_transcript_text(host, system, &transcript, OutputMode::CopyClipboard, true)
}

/// Pastes a saved transcript.
pub fn paste_transcript(core: &Core, id: &str) -> Result<OutputResult, CommandError> {
    paste_saved_in(core, &SystemOutput, id)
}

fn paste_saved_in(
    core: &Core,
    system: &impl OutputPlatform,
    id: &str,
) -> Result<OutputResult, CommandError> {
    let state = core.backend();
    let (transcript, paste_method) = {
        let db = state.db()?;
        let transcript = db
            .get_transcript_by_id(id)?
            .ok_or_else(|| transcript_not_found(id))?;
        let settings = db.get_settings()?;
        (transcript, settings.paste_method)
    };

    paste_transcript_text(core, system, &transcript, paste_method, None, None, true)
}

/// Copies a saved transcript to the clipboard.
pub fn copy_transcript(core: &Core, id: &str) -> Result<OutputResult, CommandError> {
    copy_saved(core.backend(), core.host().as_ref(), &SystemOutput, id)
}

fn copy_saved(
    state: &BackendState,
    host: &dyn Host,
    system: &impl OutputPlatform,
    id: &str,
) -> Result<OutputResult, CommandError> {
    let transcript = state
        .db()?
        .get_transcript_by_id(id)?
        .ok_or_else(|| transcript_not_found(id))?;

    copy_transcript_text(host, system, &transcript, OutputMode::CopyClipboard, true)
}

/// The entry `id` with its recording's path, and whether it is a saved entry.
/// With history off a dictation lives only in the Last Transcript Buffer,
/// which can still have a recording.
fn with_recording(
    state: &BackendState,
    id: &str,
) -> Result<Option<(Transcript, bool)>, CommandError> {
    let saved = state.db()?.get_transcript_by_id(id)?;
    let is_saved = saved.is_some();
    let entry = match saved {
        Some(entry) => Some(entry),
        // One that could not be saved is newer than the buffer's.
        None => match state.last_transcript()?.filter(|last| last.id == id) {
            Some(unsaved) => Some(unsaved),
            None => state
                .db()?
                .get_last_transcript()?
                .filter(|last| last.id == id),
        },
    };
    Ok(entry
        .filter(|entry| entry.audio_path.is_some())
        .map(|entry| (entry, is_saved)))
}

/// The entry's recording as WAV bytes, for playing it.
pub fn transcript_audio(core: &Core, id: &str) -> Result<Vec<u8>, CommandError> {
    let path = with_recording(core.backend(), id)?.and_then(|(entry, _)| entry.audio_path);
    path.and_then(|path| std::fs::read(path).ok())
        .ok_or_else(transcript_audio_missing)
}

/// Shows the entry's recording in the system's file browser, selected. Says
/// so when there is none, or its file is gone.
pub fn show_transcript_audio(core: &Core, id: &str) -> Result<(), CommandError> {
    let path = with_recording(core.backend(), id)?
        .and_then(|(entry, _)| entry.audio_path)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .ok_or_else(transcript_audio_missing)?;
    core.host().show_file(&path).map_err(|error| {
        CommandError::new(
            "show_file_failed",
            format!("Could not show the file {}. {}", path.display(), error),
        )
    })
}

/// Copies the entry's recording to the clipboard as a file, for other apps to
/// paste ([`crate::voice_files`]). Blocks while the file is copied; call it
/// off the main thread.
pub fn copy_transcript_audio(core: &Core, id: &str) -> Result<OutputResult, CommandError> {
    copy_audio_in(core.backend(), core.host().as_ref(), &SystemOutput, id)
}

/// Makes the entry's voice file, unless the entry is deleted meanwhile.
///
/// `before_copy` runs between the lookup and the copy: a test deletes there.
fn voice_file_of(
    state: &BackendState,
    id: &str,
    before_copy: impl FnOnce(),
) -> Result<(Transcript, PathBuf), CommandError> {
    let (entry, was_saved) = with_recording(state, id)?.ok_or_else(transcript_audio_missing)?;
    crate::data_hygiene::sweep_voice_files(state);
    before_copy();
    let file = crate::voice_files::make(state.dirs(), &entry)?;
    // Deleted while the file was being made: the delete may have looked for
    // voice files before this one was there, and the copy still found a
    // recording that could not be deleted (Play had it open). From here on a
    // delete finds this file.
    let still_there = with_recording(state, id).map(|now| {
        now.is_some_and(|(entry, saved)| {
            saved == was_saved
                && entry
                    .audio_path
                    .is_some_and(|path| Path::new(&path).exists())
        })
    });
    if !matches!(still_there, Ok(true)) {
        crate::voice_files::forget(state.dirs(), id);
        still_there?;
        return Err(transcript_audio_missing());
    }
    Ok((entry, file))
}

fn copy_audio_in(
    state: &BackendState,
    host: &dyn Host,
    system: &impl OutputPlatform,
    id: &str,
) -> Result<OutputResult, CommandError> {
    system.can_copy_files()?;
    let (entry, file) = voice_file_of(state, id, || ())?;

    emit_output_started(
        host,
        &entry,
        OutputAction::CopyAudio,
        &OutputMode::CopyClipboard,
        None,
    );
    let result = system.set_clipboard_file(&file).map(|()| OutputResult {
        transcript_id: entry.id.clone(),
        action: OutputAction::CopyAudio,
        status: OutputStatus::Completed,
        output_mode: OutputMode::CopyClipboard,
        paste_method: None,
        copied: true,
        pasted: false,
        clipboard_restored: None,
        clipboard_preservation: ClipboardPreservation::ReplacedWithTranscript,
        clipboard_restore_error: None,
        message: "Copied the audio as a file. Paste it into a folder or a chat.".to_string(),
    });
    finish_output(host, &entry.id, result, true, COPY_FAILED_TITLE)
}

/// Pastes the text, or types it when `paste_method` says so, and puts back
/// what a voice before it still owes the user's clipboard.
fn paste_transcript_text<S: OutputPlatform>(
    core: &Core,
    system: &S,
    transcript: &Transcript,
    paste_method: PasteMethod,
    pinned: Option<StopTarget>,
    owed: Option<Owed<S::Snapshot>>,
    emit_events: bool,
) -> Result<OutputResult, CommandError> {
    let host = core.host().as_ref();
    let output_mode = OutputMode::AutoPaste;
    if emit_events {
        emit_output_started(
            host,
            transcript,
            OutputAction::Paste,
            &output_mode,
            Some(&paste_method),
        );
    }
    let state_guard = PasteStateGuard::start(core.backend(), |snapshot| {
        emit_state_snapshot(core, snapshot)
    });
    let result = (|| {
        // The paste hotkey can fire while one of our own windows is focused;
        // the transcript must never be typed into Scribe itself.
        let block = guarded_paste_block(system, pinned)?;
        if let Some(block) = block {
            system.set_private_clipboard_text(&transcript.text)?;
            return Ok(paste_skipped_result(
                transcript,
                output_mode,
                paste_method.clone(),
                block,
            ));
        }

        // The user can still move on before the keys are sent: the window
        // just checked is the one they must go to.
        let hold_to = pinned.or_else(|| system.window_in_front().map(StopTarget::App));
        let line = one_line_for_a_terminal(system, transcript);
        let transcript = line.as_ref().unwrap_or(transcript);
        match paste_method {
            PasteMethod::DirectInsert => type_transcript(
                system,
                transcript,
                output_mode,
                hold_to,
                "Inserted via keystrokes; clipboard untouched.",
            ),
            PasteMethod::ClipboardPaste => {
                clipboard_paste(system, transcript, output_mode, hold_to, owed.as_ref())
            }
        }
    })();
    let result = put_back_owed(system, owed, result);
    drop(state_guard);

    finish_output(
        host,
        &transcript.id,
        result,
        emit_events,
        PASTE_FAILED_TITLE,
    )
}

/// The transcript as one line, when it has line breaks and a terminal is in
/// front: there each break can run what comes before it. Only text that was
/// rewritten or edited has any; a dictation is always one line
/// (`whisper::normalize_transcript_text`).
fn one_line_for_a_terminal(
    system: &impl OutputPlatform,
    transcript: &Transcript,
) -> Option<Transcript> {
    if !transcript.text.contains(LINE_BREAKS) || !system.terminal_in_front() {
        return None;
    }
    let lines = transcript.text.split(LINE_BREAKS).map(str::trim);
    let lines: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    Some(Transcript {
        text: lines.join(" "),
        ..transcript.clone()
    })
}

/// What ends a line, in one app or another.
const LINE_BREAKS: [char; 7] = [
    '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// Types the transcript into the app in front, without the clipboard.
fn type_transcript(
    system: &impl OutputPlatform,
    transcript: &Transcript,
    output_mode: OutputMode,
    hold_to: Option<StopTarget>,
    message: &str,
) -> Result<OutputResult, CommandError> {
    if let Some(block) = system.type_text(&transcript.text, hold_to)? {
        system.set_private_clipboard_text(&transcript.text)?;
        return Ok(paste_skipped_result(
            transcript,
            output_mode,
            PasteMethod::DirectInsert,
            block,
        ));
    }
    Ok(OutputResult {
        transcript_id: transcript.id.clone(),
        action: OutputAction::Paste,
        status: OutputStatus::Completed,
        output_mode,
        paste_method: Some(PasteMethod::DirectInsert),
        copied: false,
        pasted: true,
        clipboard_restored: None,
        clipboard_preservation: ClipboardPreservation::Untouched,
        clipboard_restore_error: None,
        message: message.to_string(),
    })
}

/// Announces how an output ended, when `emit_events` is set (a dictation or
/// a transcript the user picked; the selected-text transform sends nothing,
/// and neither does its `scribe:output-started`, which each path sends only
/// under the same flag):
/// `scribe:output-completed` and, for a paste that did not happen, the system
/// notification after it; or `scribe:output-failed`, exactly once, and the
/// notification titled `failed_title`. The
/// dictation relies on this being the only `scribe:output-failed` for its
/// output (`dictation::settle_output`, #156). Returns `result` unchanged.
fn finish_output(
    host: &dyn Host,
    transcript_id: &str,
    result: Result<OutputResult, CommandError>,
    emit_events: bool,
    failed_title: &str,
) -> Result<OutputResult, CommandError> {
    match result {
        Ok(result) => {
            if emit_events {
                emit_output_completed(host, &result);
            }
            Ok(result)
        }
        Err(error) => {
            if emit_events {
                emit_output_failed(host, transcript_id.to_string(), &error);
                // Always shown, like a skipped paste: the user is in another
                // app, often with Scribe's window closed.
                notify(host, failed_title, &error.message);
            }
            Err(error)
        }
    }
}

/// Copies the transcript to the clipboard and leaves it there. A copy never
/// skips a paste, so it never raises the "didn't paste" notification.
fn copy_transcript_text(
    host: &dyn Host,
    system: &impl OutputPlatform,
    transcript: &Transcript,
    output_mode: OutputMode,
    emit_events: bool,
) -> Result<OutputResult, CommandError> {
    if emit_events {
        emit_output_started(
            host,
            transcript,
            OutputAction::CopyClipboard,
            &output_mode,
            None,
        );
    }
    let result = (|| {
        system.set_clipboard_text(&transcript.text)?;

        Ok(OutputResult {
            transcript_id: transcript.id.clone(),
            action: OutputAction::CopyClipboard,
            status: OutputStatus::Completed,
            output_mode,
            paste_method: None,
            copied: true,
            pasted: false,
            clipboard_restored: None,
            clipboard_preservation: ClipboardPreservation::ReplacedWithTranscript,
            clipboard_restore_error: None,
            message: "Copied transcript to the clipboard.".to_string(),
        })
    })();

    // Always `Completed` on success, so only a failure raises a notification.
    finish_output(host, &transcript.id, result, emit_events, COPY_FAILED_TITLE)
}

fn copy_and_paste_transcript_text(
    core: &Core,
    system: &impl OutputPlatform,
    transcript: &Transcript,
    pinned: Option<StopTarget>,
    emit_events: bool,
) -> Result<OutputResult, CommandError> {
    let host = core.host().as_ref();
    let output_mode = OutputMode::CopyAndPaste;
    if emit_events {
        emit_output_started(
            host,
            transcript,
            OutputAction::CopyAndPaste,
            &output_mode,
            None,
        );
    }
    let result = (|| {
        let _state_guard = PasteStateGuard::start(core.backend(), |snapshot| {
            emit_state_snapshot(core, snapshot)
        });

        system.set_clipboard_text(&transcript.text)?;
        thread::sleep(Duration::from_millis(60));
        // The paste hotkey can fire while one of our own windows is focused;
        // the transcript must never be typed into Scribe itself. The
        // clipboard copy above is kept either way so a manual paste still works.
        let block = guarded_paste_block(system, pinned)?;
        if let Some(block) = block {
            // The text is already on the clipboard, where this mode keeps it.
            return Ok(paste_skipped_result(
                transcript,
                output_mode,
                PasteMethod::ClipboardPaste,
                block,
            ));
        }
        // The user can still move on while the line below settles: the
        // window just checked is the one the keys must go to.
        let hold_to = pinned.or_else(|| system.window_in_front().map(StopTarget::App));
        if let Some(line) = one_line_for_a_terminal(system, transcript) {
            system.set_clipboard_text(&line.text)?;
            thread::sleep(Duration::from_millis(60));
            if let Some(block) = system.paste_block(hold_to) {
                // Left as it was written, as above.
                system.set_clipboard_text(&transcript.text)?;
                return Ok(paste_skipped_result(
                    transcript,
                    output_mode,
                    PasteMethod::ClipboardPaste,
                    block,
                ));
            }
        }
        system.send_paste_shortcut()?;

        Ok(OutputResult {
            transcript_id: transcript.id.clone(),
            action: OutputAction::CopyAndPaste,
            status: OutputStatus::Completed,
            output_mode,
            paste_method: Some(PasteMethod::ClipboardPaste),
            copied: true,
            pasted: true,
            clipboard_restored: None,
            clipboard_preservation: ClipboardPreservation::ReplacedWithTranscript,
            clipboard_restore_error: None,
            message: "Copied transcript to the clipboard and pasted it.".to_string(),
        })
    })();

    finish_output(
        host,
        &transcript.id,
        result,
        emit_events,
        PASTE_FAILED_TITLE,
    )
}

/// Titles of the notifications for an output that failed.
const PASTE_FAILED_TITLE: &str = "Scribe couldn't paste";
const COPY_FAILED_TITLE: &str = "Scribe couldn't copy";

/// Longest wait for the target app to read the pasted text before Scribe
/// takes it that no app will. Generous, for an app that is only slow
/// (issue #105); one that reads normally ends the wait soon after it does.
const PASTE_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// Default "Paste (keeps your clipboard)": borrow the clipboard to send a real
/// Ctrl+V, then put the user's previous clipboard contents back. This makes the
/// insert land as a single atomic paste (unlike the keystroke path, which can
/// visibly stream characters in chat/browser/Electron apps) without
/// permanently consuming the clipboard.
///
/// Sequence: snapshot ALL current clipboard formats (raw Win32) -> lend the
/// clipboard to the transcript text -> check again that the window the text is
/// for (`hold_to`) is still in front -> send Ctrl+V -> wait until the target
/// app has read the text (on Windows this is observed, see
/// `platform::lend_clipboard_text`; elsewhere a short fixed wait) -> restore
/// every snapshotted format. When the window has changed or no app reads the
/// text, there is no restore: the text stays for the user to paste.
///
/// FIDELITY: unlike the old text-only restore, this captures the full clipboard
/// as raw bytes per format, so a previously-copied IMAGE or set of FILES
/// survives the paste, not just text. See `platform::try_save_clipboard_snapshot`
/// for the formats that are captured vs. skipped (the skipped ones — raw GDI
/// bitmap / metafile handles — virtually always co-occur with
/// a GlobalAlloc-backed variant such as CF_DIB/CF_DIBV5/CF_HDROP that IS
/// captured, so images and files still restore correctly).
///
/// What a voice still owes (`owed`) is put back instead of a new snapshot,
/// which would hold only what that voice left there.
fn clipboard_paste<S: OutputPlatform>(
    system: &S,
    transcript: &Transcript,
    output_mode: OutputMode,
    hold_to: Option<StopTarget>,
    owed: Option<&Owed<S::Snapshot>>,
) -> Result<OutputResult, CommandError> {
    let type_instead = |error: CommandError| {
        log::warn!(
            "The clipboard can't be borrowed ({}): {}",
            error.code,
            error.message
        );
        paste_without_the_clipboard(system, transcript, output_mode.clone(), hold_to)
    };
    // Borrow: snapshot every clipboard format the user currently has as raw
    // bytes so the full payload (text, image, files, ...) can be restored after
    // the paste. What can't be read can't be put back, so it is not taken.
    let owed = owed.filter(|owed| owed.stands(system));
    let saved;
    let snapshot = match owed {
        Some(owed) => &owed.snapshot,
        None => match system.save_clipboard_snapshot() {
            Ok(snapshot) => {
                saved = snapshot;
                &saved
            }
            Err(error) => return type_instead(error),
        },
    };

    // The transcript is only borrowing the clipboard, so it is kept out of
    // Clipboard History, the cloud clipboard and clipboard managers.
    let loan = match system.lend_clipboard_text(&transcript.text) {
        Ok(loan) => loan,
        // No snapshot was taken, so a clipboard that another program still
        // has shows only here.
        Err(error) if owed.is_some() => return type_instead(error),
        Err(error) => return Err(error),
    };
    // Let the clipboard write settle before the paste reads it.
    thread::sleep(Duration::from_millis(60));
    if let Some(block) = system.paste_block(hold_to) {
        system.leave_lent_text(loan);
        return Ok(paste_skipped_result(
            transcript,
            output_mode,
            PasteMethod::ClipboardPaste,
            block,
        ));
    }
    system.keys_next(&loan);
    if let Err(error) = system.send_paste_shortcut() {
        // Nothing was pasted; don't leave the transcript in place of the
        // user's clipboard.
        if let Err(restore_error) = system.restore_clipboard_snapshot(snapshot) {
            log::warn!(
                "Could not restore the clipboard after a failed paste: {}",
                restore_error.message
            );
        }
        return Err(error);
    }
    // Never put the old clipboard back before the target has read the text,
    // or it pastes the old clipboard instead of the dictation.
    let outcome = system.wait_for_read(loan, PASTE_READ_TIMEOUT);
    if outcome == platform::LoanOutcome::NotRead {
        // The loan left the text on the clipboard: it is nowhere else the
        // user can see.
        return Ok(paste_skipped_result(
            transcript,
            output_mode,
            PasteMethod::ClipboardPaste,
            PasteBlock::NotTaken,
        ));
    }

    Ok(restore_result(transcript, output_mode, outcome, || {
        system.restore_clipboard_snapshot(snapshot)
    }))
}

/// The paste while the clipboard can't be borrowed: the text is typed
/// instead, and what is on the clipboard is left alone. Text with line breaks
/// is not, because typed ones press Enter: that sends a chat message or runs
/// a command.
fn paste_without_the_clipboard(
    system: &impl OutputPlatform,
    transcript: &Transcript,
    output_mode: OutputMode,
    hold_to: Option<StopTarget>,
) -> Result<OutputResult, CommandError> {
    if transcript.text.contains(['\n', '\r']) {
        return Err(CommandError::new(
            "clipboard_unavailable",
            "Scribe couldn't use the clipboard, because it couldn't have put back what you copied.",
        ));
    }
    type_transcript(
        system,
        transcript,
        output_mode,
        hold_to,
        "Typed the text, because Scribe couldn't have put back what you copied.",
    )
}

/// Puts the user's clipboard back after a paste (unless they copied
/// something newer meanwhile) and builds the honest result for it.
fn restore_result(
    transcript: &Transcript,
    output_mode: OutputMode,
    outcome: platform::LoanOutcome,
    restore: impl FnOnce() -> Result<(), CommandError>,
) -> OutputResult {
    // Something newer than the transcript is on the clipboard: the user's
    // own clipboard is already theirs again, and a restore would wipe it.
    // When nothing was there before, the restore clears the clipboard so the
    // transcript isn't left behind.
    let replaced = outcome == platform::LoanOutcome::Replaced;
    let restore = if replaced {
        log::info!("The clipboard changed during the paste; keeping the newer contents.");
        Ok(())
    } else {
        restore()
    };

    match restore {
        Ok(()) => OutputResult {
            transcript_id: transcript.id.clone(),
            action: OutputAction::Paste,
            status: OutputStatus::Completed,
            output_mode,
            paste_method: Some(PasteMethod::ClipboardPaste),
            // We touched the clipboard transiently but put it back, so from the
            // user's perspective nothing was copied and nothing is left behind.
            copied: false,
            pasted: true,
            clipboard_restored: Some(true),
            clipboard_preservation: ClipboardPreservation::RestoredAfterPaste,
            clipboard_restore_error: None,
            message: if replaced {
                "Pasted transcript and kept what you copied meanwhile."
            } else {
                "Pasted transcript and restored your clipboard."
            }
            .to_string(),
        },
        // The paste already succeeded; only the restore failed. Report the
        // partial success honestly rather than erroring the whole operation.
        Err(error) => {
            log::warn!(
                "Could not put the clipboard back after the paste ({}): {}",
                error.code,
                error.message
            );
            OutputResult {
                transcript_id: transcript.id.clone(),
                action: OutputAction::Paste,
                status: OutputStatus::ClipboardRestoreFailed,
                output_mode,
                paste_method: Some(PasteMethod::ClipboardPaste),
                // Restore failed, so the transcript is still sitting on the
                // clipboard.
                copied: true,
                pasted: true,
                clipboard_restored: Some(false),
                clipboard_preservation: ClipboardPreservation::RestoreFailed,
                clipboard_restore_error: Some(error.message),
                message: "Pasted transcript, but couldn't restore your previous clipboard."
                    .to_string(),
            }
        }
    }
}

/// Text Scribe puts on the clipboard only to paste on the user's behalf. It
/// is marked so Windows keeps it out of Clipboard History (Win+V) and the
/// cloud clipboard, and clipboard managers skip it. Public so the selected-text
/// transform can make the same private writes.
pub fn set_private_clipboard_text(text: &str) -> Result<(), CommandError> {
    let mut clipboard = open_clipboard()?;
    platform::set_private_clipboard_text(&mut clipboard, text).map_err(clipboard_write_failed)
}

/// Text the user asked to keep on the clipboard (Copy, Copy only, Paste and
/// leave it): an ordinary write that Clipboard History may keep.
fn set_clipboard_text(text: &str) -> Result<(), CommandError> {
    open_clipboard()?
        .set_text(text.to_string())
        .map_err(clipboard_write_failed)
}

fn open_clipboard() -> Result<arboard::Clipboard, CommandError> {
    platform::open_clipboard().map_err(|error| {
        CommandError::new(
            "clipboard_unavailable",
            format!("Could not access the clipboard. {}", error),
        )
    })
}

fn clipboard_write_failed(error: arboard::Error) -> CommandError {
    CommandError::new(
        "clipboard_write_failed",
        format!(
            "Could not write transcript text to the clipboard. {}",
            error
        ),
    )
}

/// The honest result when Scribe left the text on the clipboard instead of
/// pasting it.
fn paste_skipped_result(
    transcript: &Transcript,
    output_mode: OutputMode,
    paste_method: PasteMethod,
    block: PasteBlock,
) -> OutputResult {
    log::info!(
        "Paste skipped for transcript {} ({:?}); left on the clipboard",
        transcript.id,
        block
    );
    OutputResult {
        transcript_id: transcript.id.clone(),
        action: OutputAction::CopyClipboard,
        status: OutputStatus::PasteSkipped,
        output_mode,
        paste_method: Some(paste_method),
        copied: true,
        pasted: false,
        clipboard_restored: None,
        clipboard_preservation: ClipboardPreservation::ReplacedWithTranscript,
        clipboard_restore_error: None,
        message: block.message(),
    }
}

fn emit_output_started(
    host: &dyn Host,
    transcript: &Transcript,
    action: OutputAction,
    output_mode: &OutputMode,
    paste_method: Option<&PasteMethod>,
) {
    host.emit(CoreEvent::OutputStarted(OutputStartedPayload {
        transcript_id: transcript.id.clone(),
        action,
        output_mode: output_mode.clone(),
        paste_method: paste_method.cloned(),
    }));
}

/// Logs and sends `scribe:output-completed`, then raises the system
/// notification for a paste Scribe held back.
fn emit_output_completed(host: &dyn Host, result: &OutputResult) {
    send_output_completed(host, result);
    if let Some((title, body)) = paste_skipped_notification(result) {
        notify(host, title, body);
    }
}

/// Logs and sends `scribe:output-completed`, without the notification.
fn send_output_completed(host: &dyn Host, result: &OutputResult) {
    log::info!(
        "Output {:?} {:?} for transcript {}: {}",
        result.action,
        result.status,
        result.transcript_id,
        result.message
    );
    host.emit(CoreEvent::OutputCompleted(result.clone()));
}

/// The system notification for a paste that did not happen. The text did not
/// land where the user expected and they are in another window, so this is
/// always shown, whatever the in-app notifications setting says.
fn paste_skipped_notification(result: &OutputResult) -> Option<(&'static str, &str)> {
    (result.status == OutputStatus::PasteSkipped)
        .then_some(("Scribe didn't paste", result.message.as_str()))
}

/// Best-effort system notification, shown from the backend so it works with
/// no window open. Showing does not block; failures are only logged.
pub(crate) fn notify(host: &dyn Host, title: &str, body: &str) {
    if let Err(error) = host.notify(title, body) {
        log::warn!("Could not show the \"{}\" notification: {}", title, error);
    }
}

/// Logs the failure and sends `scribe:output-failed`.
pub fn emit_output_failed(host: &dyn Host, transcript_id: String, error: &CommandError) {
    log::error!(
        "Output failed for transcript {} ({}): {}",
        transcript_id,
        error.code,
        error.message
    );
    host.emit(CoreEvent::OutputFailed(OutputFailedPayload {
        transcript_id,
        code: error.code.clone(),
        message: error.message.clone(),
    }));
}

fn no_last_transcript() -> CommandError {
    CommandError::new(
        "last_transcript_missing",
        "No transcript is available in the Last Transcript Buffer.",
    )
}

fn transcript_not_found(id: &str) -> CommandError {
    CommandError::new(
        "transcript_not_found",
        format!("Could not find transcript '{}'.", id),
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputStartedPayload {
    pub transcript_id: String,
    pub action: OutputAction,
    pub output_mode: OutputMode,
    pub paste_method: Option<PasteMethod>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputFailedPayload {
    pub transcript_id: String,
    pub code: String,
    pub message: String,
}

/// Shows Pasting while a paste runs, when the dictation state was Ready, and
/// goes back to Ready when dropped. `publish` sends each new state out; the
/// paste paths pass `dictation_state::emit_state_snapshot` (the `audio`
/// lane's).
struct PasteStateGuard<'a, F: Fn(&AppStateSnapshot)> {
    state: &'a BackendState,
    publish: F,
    active: bool,
}

impl<'a, F: Fn(&AppStateSnapshot)> PasteStateGuard<'a, F> {
    fn start(state: &'a BackendState, publish: F) -> Self {
        let active = state
            .app_state()
            .map(|state| state.snapshot().status == AppStatus::Ready)
            .unwrap_or(false);

        if active {
            if let Ok(snapshot) = state.transition_app_state(AppEvent::StartPasting) {
                publish(&snapshot);
            }
        }

        Self {
            state,
            publish,
            active,
        }
    }
}

impl<F: Fn(&AppStateSnapshot)> Drop for PasteStateGuard<'_, F> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }

        if let Ok(snapshot) = self.state.transition_app_state(AppEvent::PasteCompleted) {
            (self.publish)(&snapshot);
        }
    }
}

/// Whether pasting into other apps needs a permission, whether it has been
/// given, and how dictations reach other apps right now.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PastePermission {
    pub required: bool,
    pub granted: bool,
    /// Which permission: "accessibility" (macOS, granted in System
    /// Settings), "waylandPortal" (Linux on Wayland, granted once in a
    /// desktop dialog) or "none".
    pub kind: &'static str,
    /// The user turned the Wayland request down; Scribe copies instead and
    /// doesn't ask again on its own.
    pub declined: bool,
    /// The insert method in effect (the Dashboard shows it).
    pub method: crate::platform::InsertMethod,
}

/// The paste permission on this system right now.
pub fn paste_permission() -> PastePermission {
    let method = crate::platform::insert_method();
    #[cfg(target_os = "macos")]
    {
        PastePermission {
            required: true,
            granted: crate::platform::accessibility_granted(),
            kind: "accessibility",
            declined: false,
            method,
        }
    }
    #[cfg(target_os = "linux")]
    {
        use crate::platform::PortalPaste;
        match crate::platform::wayland_paste_permission() {
            Some((state, granted)) => PastePermission {
                required: true,
                granted,
                kind: "waylandPortal",
                declined: state == PortalPaste::Declined,
                method,
            },
            // X11 lets any app send keystrokes.
            None => PastePermission {
                required: false,
                granted: true,
                kind: "none",
                declined: false,
                method,
            },
        }
    }
    // Windows lets any app send keystrokes.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        PastePermission {
            required: false,
            granted: true,
            kind: "none",
            declined: false,
            method,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_core::TestCore;
    use crate::host::{HostCall, Recorded, RecordingHost};
    use std::sync::{Arc, Mutex};

    const EDITOR: PasteTarget = PasteTarget {
        window: 10,
        process_id: 100,
    };
    const EDITOR_OTHER_WINDOW: PasteTarget = PasteTarget {
        window: 11,
        process_id: 100,
    };
    const CHAT: PasteTarget = PasteTarget {
        window: 20,
        process_id: 200,
    };

    fn app(target: PasteTarget) -> Option<StopTarget> {
        Some(StopTarget::App(target))
    }

    /// The reason when the window in front is no dialog of the pinned one.
    fn paste_block_reason(
        pinned: Option<StopTarget>,
        current: Option<PasteTarget>,
        elevated: bool,
    ) -> Option<PasteBlock> {
        super::paste_block_reason(pinned, current, |_, _| false, elevated)
    }

    /// The end of a paste.
    fn finish_output(
        host: &dyn Host,
        transcript_id: &str,
        result: Result<OutputResult, CommandError>,
        emit_events: bool,
    ) -> Result<OutputResult, CommandError> {
        super::finish_output(host, transcript_id, result, emit_events, PASTE_FAILED_TITLE)
    }

    #[test]
    fn pastes_into_the_window_the_dictation_stopped_in() {
        assert_eq!(paste_block_reason(app(EDITOR), Some(EDITOR), false), None);
    }

    /// Another window of the same app is another document or conversation; a
    /// dialog of the window the user stopped in is still that window.
    #[test]
    fn another_window_of_the_same_app_takes_the_text_only_as_a_dialog() {
        assert_eq!(
            paste_block_reason(app(EDITOR), Some(EDITOR_OTHER_WINDOW), false),
            Some(PasteBlock::FocusChanged)
        );
        let owned = |current: PasteTarget, target: PasteTarget| {
            (current, target) == (EDITOR_OTHER_WINDOW, EDITOR)
        };
        let with_dialog =
            |pinned, current| super::paste_block_reason(app(pinned), Some(current), owned, false);
        assert_eq!(with_dialog(EDITOR, EDITOR_OTHER_WINDOW), None);
        // The dialog closed and its window came back: not a dialog of it.
        assert_eq!(
            with_dialog(EDITOR_OTHER_WINDOW, EDITOR),
            Some(PasteBlock::FocusChanged)
        );
    }

    #[test]
    fn copies_instead_when_the_user_switched_apps_after_the_stop() {
        assert_eq!(
            paste_block_reason(app(EDITOR), Some(CHAT), false),
            Some(PasteBlock::FocusChanged)
        );
        // An unreadable foreground window is treated as a switch, not a match.
        assert_eq!(
            paste_block_reason(app(EDITOR), None, false),
            Some(PasteBlock::FocusChanged)
        );
    }

    /// A stop that found no app (the desktop or the taskbar in front, or no
    /// window readable even after the grace) never pastes, whatever is in
    /// front later.
    #[test]
    fn a_stop_with_no_app_in_front_never_pastes() {
        for pinned in [StopTarget::NotAnApp, StopTarget::Unknown] {
            for current in [Some(EDITOR), Some(CHAT), None] {
                assert_eq!(
                    paste_block_reason(Some(pinned), current, false),
                    Some(PasteBlock::NoApp),
                    "{pinned:?} with {current:?} in front"
                );
            }
        }
    }

    #[test]
    fn unknown_process_ids_never_match() {
        let unknown = |window| PasteTarget {
            window,
            process_id: 0,
        };
        assert_eq!(
            paste_block_reason(app(unknown(10)), Some(unknown(20)), false),
            Some(PasteBlock::FocusChanged)
        );
        assert_eq!(
            paste_block_reason(app(unknown(10)), Some(unknown(10)), false),
            None
        );
    }

    #[test]
    fn a_system_that_cant_tell_windows_pastes_unguarded() {
        // Linux on Wayland, or an X window manager without an active window:
        // the paste goes ahead as it always did, whatever is in front.
        let untracked = Some(StopTarget::Untracked);
        assert_eq!(paste_block_reason(untracked, Some(CHAT), false), None);
        assert_eq!(paste_block_reason(untracked, None, false), None);
        // Elevation is still checked.
        assert_eq!(
            paste_block_reason(untracked, Some(CHAT), true),
            Some(PasteBlock::Elevated)
        );
    }

    #[test]
    fn without_a_pinned_window_any_target_is_fine() {
        assert_eq!(paste_block_reason(None, Some(CHAT), false), None);
        assert_eq!(paste_block_reason(None, None, false), None);
    }

    #[test]
    fn never_pastes_into_an_elevated_window() {
        assert_eq!(
            paste_block_reason(app(EDITOR), Some(EDITOR), true),
            Some(PasteBlock::Elevated)
        );
        assert_eq!(
            paste_block_reason(None, Some(CHAT), true),
            Some(PasteBlock::Elevated)
        );
    }

    #[test]
    fn skipped_paste_messages_tell_the_user_what_to_do() {
        for block in [
            PasteBlock::FocusChanged,
            PasteBlock::Elevated,
            PasteBlock::Unavailable("Scribe can't paste into Wayland apps yet."),
            PasteBlock::NoApp,
            PasteBlock::NotTaken,
            PasteBlock::KeyHeld,
        ] {
            assert!(block.message().ends_with(&format!(
                "Copied. Press {} to paste.",
                platform::PASTE_SHORTCUT
            )));
        }
    }

    #[test]
    fn only_a_skipped_paste_raises_a_system_notification() {
        let transcript = Transcript::new_last_buffer("hello", Some(100), None, None).unwrap();
        let skipped = paste_skipped_result(
            &transcript,
            OutputMode::AutoPaste,
            PasteMethod::ClipboardPaste,
            PasteBlock::FocusChanged,
        );
        assert_eq!(
            paste_skipped_notification(&skipped),
            Some(("Scribe didn't paste", skipped.message.as_str()))
        );

        let pasted = OutputResult {
            status: OutputStatus::Completed,
            pasted: true,
            ..skipped.clone()
        };
        assert_eq!(paste_skipped_notification(&pasted), None);
    }

    fn recording_host() -> crate::host::RecordingHost {
        crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts("/d".into(), "/c".into(), "/l".into(), None, None),
            crate::host::Flavor::Stable,
        )
    }

    /// The (name, JSON payload) of every event the host was sent.
    fn sent(host: &crate::host::RecordingHost) -> Vec<(&'static str, serde_json::Value)> {
        host.events()
            .iter()
            .map(|event| (event.name(), serde_json::to_value(event).unwrap()))
            .collect()
    }

    #[test]
    fn output_events_go_to_the_host_with_todays_names_and_payloads() {
        let host = recording_host();
        let transcript = Transcript::new_last_buffer("hello", Some(100), None, None).unwrap();

        emit_output_started(
            &host,
            &transcript,
            OutputAction::Paste,
            &OutputMode::AutoPaste,
            Some(&PasteMethod::ClipboardPaste),
        );
        let completed = paste_skipped_result(
            &transcript,
            OutputMode::AutoPaste,
            PasteMethod::ClipboardPaste,
            PasteBlock::FocusChanged,
        );
        send_output_completed(&host, &completed);
        emit_output_failed(
            &host,
            transcript.id.clone(),
            &CommandError::new("clipboard_unavailable", "Could not access the clipboard."),
        );

        assert_eq!(
            sent(&host),
            [
                (
                    "scribe:output-started",
                    serde_json::json!({
                        "transcriptId": transcript.id,
                        "action": "paste",
                        "outputMode": "auto_paste",
                        "pasteMethod": "clipboard_paste",
                    })
                ),
                (
                    "scribe:output-completed",
                    serde_json::to_value(&completed).unwrap()
                ),
                (
                    "scribe:output-failed",
                    serde_json::json!({
                        "transcriptId": transcript.id,
                        "code": "clipboard_unavailable",
                        "message": "Could not access the clipboard.",
                    })
                ),
            ]
        );
    }

    fn skipped_paste(transcript: &Transcript) -> OutputResult {
        paste_skipped_result(
            transcript,
            OutputMode::AutoPaste,
            PasteMethod::ClipboardPaste,
            PasteBlock::FocusChanged,
        )
    }

    fn not_pasted() -> CommandError {
        CommandError::new("paste_failed", "Could not send the paste shortcut.")
    }

    #[test]
    fn a_skipped_paste_is_announced_then_notified() {
        let host = recording_host();
        let transcript = Transcript::new_last_buffer("hello", Some(100), None, None).unwrap();
        let skipped = skipped_paste(&transcript);

        let result = finish_output(&host, &transcript.id, Ok(skipped.clone()), true).unwrap();

        assert_eq!(result.status, OutputStatus::PasteSkipped);
        assert_eq!(
            host.sequence(),
            [
                Recorded::Event(
                    "scribe:output-completed",
                    serde_json::to_value(&skipped).unwrap()
                ),
                Recorded::Call(HostCall::Notify {
                    title: "Scribe didn't paste".to_string(),
                    body: skipped.message.clone(),
                }),
            ]
        );
        assert_eq!(
            host.calls(),
            [HostCall::Notify {
                title: "Scribe didn't paste".to_string(),
                body: skipped.message,
            }]
        );
    }

    #[test]
    fn a_failed_notification_is_only_logged() {
        let host = recording_host();
        host.fail(crate::host::Failing::Notify);
        let transcript = Transcript::new_last_buffer("hello", Some(100), None, None).unwrap();
        let skipped = skipped_paste(&transcript);

        // The paste was still held back and announced: the result and the
        // event stand, and no failure is announced for the notification.
        let result = finish_output(&host, &transcript.id, Ok(skipped.clone()), true).unwrap();

        assert_eq!(result.status, OutputStatus::PasteSkipped);
        assert_eq!(
            host.sequence(),
            [
                Recorded::Event(
                    "scribe:output-completed",
                    serde_json::to_value(&skipped).unwrap()
                ),
                Recorded::Call(HostCall::Notify {
                    title: "Scribe didn't paste".to_string(),
                    body: skipped.message.clone(),
                }),
            ]
        );
        assert_eq!(host.calls().len(), 1);
    }

    #[test]
    fn an_output_without_events_sends_nothing() {
        // The selected-text transform pastes with events off: neither the
        // outcome nor the "didn't paste" notification reaches the host.
        let host = recording_host();
        let transcript = Transcript::new_last_buffer("hello", Some(100), None, None).unwrap();

        let result =
            finish_output(&host, &transcript.id, Ok(skipped_paste(&transcript)), false).unwrap();
        assert_eq!(result.status, OutputStatus::PasteSkipped);
        let error = finish_output(&host, &transcript.id, Err(not_pasted()), false).unwrap_err();
        assert_eq!(error.code, "paste_failed");

        assert!(host.sequence().is_empty());
        assert!(host.events().is_empty());
        assert!(host.calls().is_empty());
    }

    fn backend() -> (BackendState, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "scribe-output-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let backend = BackendState::new(
            crate::db::Database::in_memory().unwrap(),
            root.join("recordings"),
            crate::data_hygiene::DataDirs {
                data_dir: root.join("data"),
                cache_dir: root.join("cache"),
            },
        );
        (backend, root)
    }

    fn to_ready(state: &BackendState) {
        for event in [
            AppEvent::StartRecording,
            AppEvent::StopRecording,
            AppEvent::ValidAudio,
            AppEvent::TranscriptionSucceeded,
        ] {
            state.transition_app_state(event).unwrap();
        }
    }

    fn status(state: &BackendState) -> AppStatus {
        state.app_state().unwrap().snapshot().status
    }

    #[test]
    fn copying_with_nothing_to_copy_fails_before_any_event() {
        let (state, root) = backend();
        let host = Arc::new(recording_host());
        let system = FakeSystem::new(&host);

        let error = copy_last(&state, host.as_ref(), &system).unwrap_err();
        assert_eq!(error.code, "last_transcript_missing");
        let error = copy_saved(&state, host.as_ref(), &system, "no-such-id").unwrap_err();
        assert_eq!(error.code, "transcript_not_found");
        assert!(error.message.contains("no-such-id"));

        assert!(host.events().is_empty());
        assert!(system.calls().is_empty(), "nothing reached the system");
        let _ = std::fs::remove_dir_all(root);
    }

    // The real clipboard paste needs a real clipboard and a window to paste
    // into; the Windows end-to-end test drives it (including an app that
    // reads the clipboard late, issue #105). These tests cover how the
    // wait's outcome and the restore turn into the result the user sees; the
    // tests on `FakeSystem` below cover the order of its steps.

    use crate::platform::LoanOutcome;

    fn restore_with(outcome: LoanOutcome, works: bool) -> (OutputResult, bool) {
        let transcript = Transcript::new_last_buffer("hello", Some(100), None, None).unwrap();
        let mut restored = false;
        let result = restore_result(&transcript, OutputMode::AutoPaste, outcome, || {
            restored = true;
            if works {
                Ok(())
            } else {
                Err(CommandError::new(
                    "clipboard_set_failed",
                    "clipboard write failed",
                ))
            }
        });
        (result, restored)
    }

    #[test]
    fn restores_the_clipboard_once_the_paste_was_read() {
        for outcome in [LoanOutcome::Read, LoanOutcome::Unobserved] {
            let (result, restored) = restore_with(outcome, true);
            assert!(restored, "{outcome:?} must restore the clipboard");
            assert_eq!(result.status, OutputStatus::Completed);
            assert_eq!(
                result.clipboard_preservation,
                ClipboardPreservation::RestoredAfterPaste
            );
            // The clipboard was put back, so from the user's view nothing was kept.
            assert!(!result.copied);
            assert!(result.pasted);
            assert_eq!(result.clipboard_restored, Some(true));
            assert!(result.clipboard_restore_error.is_none());
        }
    }

    #[test]
    fn never_overwrites_something_copied_during_the_paste() {
        let (result, restored) = restore_with(LoanOutcome::Replaced, false);
        assert!(
            !restored,
            "a newer copy must not be replaced by the old clipboard"
        );
        assert_eq!(result.status, OutputStatus::Completed);
        assert!(!result.copied);
    }

    #[test]
    fn a_failed_restore_is_reported_honestly() {
        let (result, restored) = restore_with(LoanOutcome::Read, false);
        assert!(restored);
        // The paste still landed; only the restore failed, so the transcript
        // is still on the clipboard.
        assert_eq!(result.status, OutputStatus::ClipboardRestoreFailed);
        assert_eq!(
            result.clipboard_preservation,
            ClipboardPreservation::RestoreFailed
        );
        assert!(result.pasted);
        assert!(result.copied);
        assert_eq!(result.clipboard_restored, Some(false));
        assert_eq!(
            result.clipboard_restore_error.as_deref(),
            Some("clipboard write failed")
        );
    }

    // The output paths on a `FakeSystem`: nothing here types, pastes or
    // touches the clipboard of the machine the tests run on.

    /// A call an output path made to the system.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Sys {
        EnsureForeignFocus,
        /// With the dictation's pinned target, so a path that drops it fails.
        PasteBlock(Option<StopTarget>),
        TypeText(String),
        SetPrivateClipboardText(String),
        SetClipboardText(String),
        /// With the file's name.
        SetClipboardFile(String),
        SendPasteShortcut,
        SaveClipboardSnapshot,
        LendClipboardText(String),
        /// With the file's name.
        LendClipboardFile(String),
        WaitForModifierRelease,
        KeysNext,
        WaitForRead,
        WaitForFileRead,
        LeaveLentText,
        RestoreClipboardSnapshot,
    }

    /// What is on the fake clipboard at first, and what the user puts there
    /// while Scribe is at work.
    const COPIED: &str = "what the user copied";
    const NEWER: &str = "what the user copied meanwhile";

    /// Records each call with how many entries the host's ordered log held
    /// when it came, so [`trace`] can place it among the events. It can fail
    /// kinds of call and hold a paste back.
    struct FakeSystem {
        host: Arc<RecordingHost>,
        calls: Mutex<Vec<(Sys, usize)>>,
        /// The kinds of call that fail, and how many of each do.
        failing: Vec<(std::mem::Discriminant<Sys>, usize)>,
        /// What is on the clipboard, and its change counter.
        clipboard: Mutex<(String, u32)>,
        /// What a failed write leaves on the clipboard: what was there, or
        /// this (nothing, when it was cleared and then refused the rest).
        failed_write_leaves: Option<&'static str>,
        block: Option<PasteBlock>,
        /// How many paste checks pass before `block` holds the paste back.
        passes: usize,
        /// The window in front.
        front: Option<PasteTarget>,
        /// It is a terminal.
        terminal: bool,
        /// What the app does with the paste.
        outcome: LoanOutcome,
        /// And with a pasted file.
        file_outcome: LoanOutcome,
        /// The Paste last hotkey is never let go.
        key_held: bool,
        /// What `paste_unavailable` answers (a system that can't paste).
        unavailable: Option<&'static str>,
        /// How many times the paste was got ready (`prepare_paste`: on
        /// Wayland, the portal's permission dialog).
        prepared: std::sync::atomic::AtomicUsize,
    }

    impl FakeSystem {
        fn new(host: &Arc<RecordingHost>) -> Self {
            Self {
                host: host.clone(),
                calls: Mutex::new(Vec::new()),
                failing: Vec::new(),
                clipboard: Mutex::new((COPIED.to_string(), 0)),
                failed_write_leaves: None,
                block: None,
                passes: 0,
                front: None,
                terminal: false,
                outcome: LoanOutcome::Read,
                file_outcome: LoanOutcome::Read,
                key_held: false,
                unavailable: None,
                prepared: Default::default(),
            }
        }

        fn times_prepared(&self) -> usize {
            self.prepared.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn unable_to_paste(mut self, reason: &'static str) -> Self {
            self.unavailable = Some(reason);
            self
        }

        /// Fails every call of the kind `call` names (its text is ignored).
        fn failing(mut self, call: Sys) -> Self {
            self.fail(call, usize::MAX);
            self
        }

        /// Fails only the first `times` calls of that kind.
        fn fail(&mut self, call: Sys, times: usize) {
            self.failing.push((std::mem::discriminant(&call), times));
        }

        fn blocking(mut self, block: PasteBlock) -> Self {
            self.block = Some(block);
            self
        }

        fn calls(&self) -> Vec<Sys> {
            let calls = self.calls.lock().unwrap();
            calls.iter().map(|(call, _)| call.clone()).collect()
        }

        /// How many calls came of the kind `call` names.
        fn count(&self, call: &Sys) -> usize {
            let kind = std::mem::discriminant(call);
            let calls = self.calls().into_iter();
            calls
                .filter(|call| std::mem::discriminant(call) == kind)
                .count()
        }

        fn on_clipboard(&self) -> String {
            self.clipboard.lock().unwrap().0.clone()
        }

        fn put_on_clipboard(&self, content: &str) {
            let mut clipboard = self.clipboard.lock().unwrap();
            *clipboard = (content.to_string(), clipboard.1 + 1);
        }

        fn record(&self, call: Sys) -> Result<(), CommandError> {
            let at = self.host.sequence().len();
            let (kind, earlier) = (std::mem::discriminant(&call), self.count(&call));
            let mut failing = self.failing.iter();
            let fails = failing.any(|(failing, times)| *failing == kind && earlier < *times);
            let error = fails.then(|| failure_of(&call));
            self.calls.lock().unwrap().push((call, at));
            error.map_or(Ok(()), Err)
        }

        /// [`Self::record`] for a call that puts `content` on the clipboard.
        fn write(&self, call: Sys, content: &str) -> Result<(), CommandError> {
            let Err(mut error) = self.record(call) else {
                self.put_on_clipboard(content);
                return Ok(());
            };
            if let Some(left) = self.failed_write_leaves {
                self.put_on_clipboard(left);
                if left.is_empty() {
                    error.code = "clipboard_set_failed".to_string();
                }
            }
            Err(error)
        }
    }

    fn failure_of(call: &Sys) -> CommandError {
        CommandError::new("system_failed", format!("{call:?} failed."))
    }

    impl OutputPlatform for FakeSystem {
        /// What was on the clipboard.
        type Snapshot = String;
        type Loan = ();

        fn paste_unavailable(&self) -> Option<&'static str> {
            self.unavailable
        }

        fn prepare_paste(&self) -> Option<&'static str> {
            self.prepared
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            None
        }

        fn paste_key_let_go(&self) -> bool {
            !self.key_held
        }

        fn ensure_foreign_focus(&self) -> Result<(), CommandError> {
            self.record(Sys::EnsureForeignFocus)
        }

        fn window_in_front(&self) -> Option<PasteTarget> {
            self.front
        }

        fn terminal_in_front(&self) -> bool {
            self.terminal
        }

        fn paste_block(&self, pinned: Option<StopTarget>) -> Option<PasteBlock> {
            let checked = |call: &Sys| matches!(call, Sys::PasteBlock(_));
            let passed = self.calls().iter().filter(|call| checked(call)).count();
            let _ = self.record(Sys::PasteBlock(pinned));
            self.block.filter(|_| passed >= self.passes)
        }

        fn type_text(
            &self,
            text: &str,
            hold_to: Option<StopTarget>,
        ) -> Result<Option<PasteBlock>, CommandError> {
            if let Some(block) = self.paste_block(hold_to) {
                return Ok(Some(block));
            }
            self.record(Sys::TypeText(text.to_string())).map(|()| None)
        }

        fn set_private_clipboard_text(&self, text: &str) -> Result<(), CommandError> {
            self.write(Sys::SetPrivateClipboardText(text.to_string()), text)
        }

        fn set_clipboard_text(&self, text: &str) -> Result<(), CommandError> {
            self.write(Sys::SetClipboardText(text.to_string()), text)
        }

        fn can_copy_files(&self) -> Result<(), CommandError> {
            match self.unavailable {
                Some(reason) => Err(CommandError::new("file_clipboard_unsupported", reason)),
                None => Ok(()),
            }
        }

        fn set_clipboard_file(&self, path: &Path) -> Result<(), CommandError> {
            assert!(path.is_absolute() && path.is_file());
            let name = path.file_name().unwrap().to_string_lossy();
            self.write(Sys::SetClipboardFile(name.to_string()), &name)
        }

        fn send_paste_shortcut(&self) -> Result<(), CommandError> {
            self.record(Sys::SendPasteShortcut)
        }

        fn save_clipboard_snapshot(&self) -> Result<String, CommandError> {
            self.record(Sys::SaveClipboardSnapshot)?;
            Ok(self.on_clipboard())
        }

        fn lend_clipboard_text(&self, text: &str) -> Result<(), CommandError> {
            self.write(Sys::LendClipboardText(text.to_string()), text)
        }

        fn lend_clipboard_file(&self, path: &Path) -> Result<(), CommandError> {
            assert!(path.is_absolute() && path.is_file());
            let name = path.file_name().unwrap().to_string_lossy();
            self.write(Sys::LendClipboardFile(name.to_string()), &name)
        }

        fn wait_for_modifier_release(&self) {
            let _ = self.record(Sys::WaitForModifierRelease);
        }

        fn wait_for_file_read(&self, _loan: (), _timeout: Duration) -> platform::LoanOutcome {
            let _ = self.record(Sys::WaitForFileRead);
            if self.file_outcome == LoanOutcome::Replaced {
                self.put_on_clipboard(NEWER);
            }
            self.file_outcome
        }

        fn keys_next(&self, _loan: &()) {
            let _ = self.record(Sys::KeysNext);
        }

        fn wait_for_read(&self, _loan: (), _timeout: Duration) -> platform::LoanOutcome {
            let _ = self.record(Sys::WaitForRead);
            self.outcome
        }

        fn leave_lent_text(&self, _loan: ()) {
            let _ = self.record(Sys::LeaveLentText);
        }

        fn restore_clipboard_snapshot(&self, snapshot: &String) -> Result<(), CommandError> {
            self.write(Sys::RestoreClipboardSnapshot, snapshot)
        }

        fn clipboard_changes(&self) -> u32 {
            self.clipboard.lock().unwrap().1
        }
    }

    /// One ordered log of the host's events and calls and the system's
    /// calls: an app-state event shows its status, a system call its
    /// `Debug` text.
    fn trace(host: &RecordingHost, system: &FakeSystem) -> Vec<String> {
        let sequence = host.sequence();
        let calls = system.calls.lock().unwrap().clone();
        let mut calls = calls.into_iter().peekable();
        let mut out = Vec::new();
        for (index, recorded) in sequence.iter().enumerate() {
            while let Some((call, _)) = calls.next_if(|(_, at)| *at <= index) {
                out.push(format!("{call:?}"));
            }
            out.push(match recorded {
                Recorded::Event("scribe:app-state", payload) => {
                    format!("scribe:app-state {}", payload["status"].as_str().unwrap())
                }
                Recorded::Event(name, _) => name.to_string(),
                Recorded::Call(HostCall::Notify { title, .. }) => format!("notify {title}"),
                Recorded::Call(call) => format!("{call:?}"),
            });
        }
        out.extend(calls.map(|(call, _)| format!("{call:?}")));
        out
    }

    fn settings(output_mode: OutputMode, paste_method: PasteMethod) -> AppSettings {
        AppSettings {
            output_mode,
            paste_method,
            ..AppSettings::default()
        }
    }

    fn hello() -> Transcript {
        Transcript::new_last_buffer("hello", Some(100), None, None).unwrap()
    }

    /// The default paste after a dictation: the state shows Pasting around
    /// every step of the borrow (published through `emit_state_snapshot`),
    /// then Ready, then the outcome is announced.
    #[test]
    fn a_clipboard_paste_runs_between_pasting_and_ready() {
        let test = TestCore::new();
        to_ready(test.core.backend());
        let system = FakeSystem::new(&test.host);

        let result = handle_transcription_output_in(
            &test.core,
            &system,
            &hello(),
            &settings(OutputMode::AutoPaste, PasteMethod::ClipboardPaste),
        )
        .unwrap()
        .unwrap();

        assert_eq!(result.status, OutputStatus::Completed);
        assert_eq!(
            result.clipboard_preservation,
            ClipboardPreservation::RestoredAfterPaste
        );
        assert_eq!(
            trace(&test.host, &system),
            [
                "scribe:output-started",
                "scribe:app-state Pasting",
                "EnsureForeignFocus",
                "PasteBlock(None)",
                "SaveClipboardSnapshot",
                "LendClipboardText(\"hello\")",
                "PasteBlock(None)",
                "KeysNext",
                "SendPasteShortcut",
                "WaitForRead",
                "RestoreClipboardSnapshot",
                "scribe:app-state Ready",
                "scribe:output-completed",
            ]
        );
        // The announcement carries the whole outcome, once.
        let completed = test
            .host
            .events()
            .into_iter()
            .filter(|event| event.name() == "scribe:output-completed")
            .map(|event| event.payload())
            .collect::<Vec<_>>();
        assert_eq!(completed, [serde_json::to_value(&result).unwrap()]);
        assert_eq!(status(test.core.backend()), AppStatus::Ready);
        // Each state went to the status file as well as the event.
        let status_file =
            std::fs::read_to_string(test.core.paths().cache_dir().join("status.json")).unwrap();
        assert!(status_file.contains("\"Ready\""), "{status_file}");
        test.core.shutdown();
    }

    /// Every way a dictation's output can fail, on each of the three paths:
    /// the failure is announced exactly once, after the state is back to
    /// Ready, and the steps after the failed one never run.
    #[test]
    fn each_output_path_announces_a_failure_exactly_once() {
        let cases = [
            (
                settings(OutputMode::AutoPaste, PasteMethod::DirectInsert),
                Sys::TypeText(String::new()),
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "PasteBlock(None)",
                    "TypeText(\"hello\")",
                    "scribe:app-state Ready",
                    "scribe:output-failed",
                ],
            ),
            (
                settings(OutputMode::AutoPaste, PasteMethod::DirectInsert),
                Sys::EnsureForeignFocus,
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "scribe:app-state Ready",
                    "scribe:output-failed",
                ],
            ),
            (
                // A paste that could not be sent puts the user's clipboard
                // back before it fails.
                settings(OutputMode::AutoPaste, PasteMethod::ClipboardPaste),
                Sys::SendPasteShortcut,
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "SaveClipboardSnapshot",
                    "LendClipboardText(\"hello\")",
                    "PasteBlock(None)",
                    "KeysNext",
                    "SendPasteShortcut",
                    "RestoreClipboardSnapshot",
                    "scribe:app-state Ready",
                    "scribe:output-failed",
                ],
            ),
            (
                settings(OutputMode::AutoPaste, PasteMethod::ClipboardPaste),
                Sys::LendClipboardText(String::new()),
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "SaveClipboardSnapshot",
                    "LendClipboardText(\"hello\")",
                    "scribe:app-state Ready",
                    "scribe:output-failed",
                ],
            ),
            (
                // A copy has no paste, so the state is left alone.
                settings(OutputMode::CopyClipboard, PasteMethod::ClipboardPaste),
                Sys::SetClipboardText(String::new()),
                vec![
                    "scribe:output-started",
                    "SetClipboardText(\"hello\")",
                    "scribe:output-failed",
                ],
            ),
            (
                settings(OutputMode::CopyAndPaste, PasteMethod::ClipboardPaste),
                Sys::SendPasteShortcut,
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "SetClipboardText(\"hello\")",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "SendPasteShortcut",
                    "scribe:app-state Ready",
                    "scribe:output-failed",
                ],
            ),
            (
                settings(OutputMode::CopyAndPaste, PasteMethod::ClipboardPaste),
                Sys::SetClipboardText(String::new()),
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "SetClipboardText(\"hello\")",
                    "scribe:app-state Ready",
                    "scribe:output-failed",
                ],
            ),
        ];

        for (settings, failing, mut expected) in cases {
            // And told outside Scribe's window, which may be closed.
            expected.push(if settings.output_mode == OutputMode::CopyClipboard {
                "notify Scribe couldn't copy"
            } else {
                "notify Scribe couldn't paste"
            });
            let test = TestCore::new();
            to_ready(test.core.backend());
            let system = FakeSystem::new(&test.host).failing(failing);
            let transcript = hello();

            let error = handle_transcription_output_in(&test.core, &system, &transcript, &settings)
                .unwrap_err();

            let failed_call = system.calls().last().cloned().unwrap();
            assert_eq!(error.code, "system_failed", "{settings:?}");
            assert_eq!(
                trace(&test.host, &system),
                expected,
                "{:?} {:?}",
                settings.output_mode,
                settings.paste_method
            );
            let failed = test
                .host
                .events()
                .into_iter()
                .filter(|event| event.name() == "scribe:output-failed")
                .map(|event| event.payload())
                .collect::<Vec<_>>();
            let reported = if failed_call == Sys::RestoreClipboardSnapshot {
                // The restore after a failed paste succeeded; the paste's
                // own error is the one reported.
                failure_of(&Sys::SendPasteShortcut)
            } else {
                failure_of(&failed_call)
            };
            assert_eq!(
                failed,
                [serde_json::json!({
                    "transcriptId": transcript.id,
                    "code": "system_failed",
                    "message": reported.message,
                })]
            );
            // The notification says why, in the same words.
            let bodies = test
                .host
                .calls()
                .into_iter()
                .filter_map(|call| match call {
                    HostCall::Notify { body, .. } => Some(body),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(bodies, [reported.message]);
            assert_eq!(status(test.core.backend()), AppStatus::Ready);
            test.core.shutdown();
        }
    }

    /// A paste Scribe held back leaves the text on the clipboard (privately
    /// for a paste, as asked for Copy + Paste) and is announced, then
    /// notified; nothing is typed or pasted.
    #[test]
    fn a_held_back_paste_is_copied_then_announced_then_notified() {
        let cases = [
            (
                settings(OutputMode::AutoPaste, PasteMethod::ClipboardPaste),
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "SetPrivateClipboardText(\"hello\")",
                    "scribe:app-state Ready",
                    "scribe:output-completed",
                    "notify Scribe didn't paste",
                ],
            ),
            (
                settings(OutputMode::CopyAndPaste, PasteMethod::ClipboardPaste),
                vec![
                    "scribe:output-started",
                    "scribe:app-state Pasting",
                    "SetClipboardText(\"hello\")",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "scribe:app-state Ready",
                    "scribe:output-completed",
                    "notify Scribe didn't paste",
                ],
            ),
        ];

        for (settings, expected) in cases {
            let test = TestCore::new();
            to_ready(test.core.backend());
            let system = FakeSystem::new(&test.host).blocking(PasteBlock::FocusChanged);

            let result = handle_transcription_output_in(&test.core, &system, &hello(), &settings)
                .unwrap()
                .unwrap();

            assert_eq!(result.status, OutputStatus::PasteSkipped);
            assert!(!result.pasted);
            assert_eq!(trace(&test.host, &system), expected, "{settings:?}");
            test.core.shutdown();
        }
    }

    /// Dictates "hello" into `system`, with the default paste or by typing.
    fn dictate(
        system: impl FnOnce(FakeSystem) -> FakeSystem,
        paste_method: PasteMethod,
    ) -> (OutputResult, Vec<String>) {
        let test = TestCore::new();
        to_ready(test.core.backend());
        let system = system(FakeSystem::new(&test.host));
        let settings = settings(OutputMode::AutoPaste, paste_method);
        let result = handle_transcription_output_in(&test.core, &system, &hello(), &settings)
            .unwrap()
            .unwrap();
        let trace = trace(&test.host, &system);
        test.core.shutdown();
        (result, trace)
    }

    /// Nothing read the text after the keystroke: that is no paste. The text
    /// stays on the clipboard (the loan leaves it there), the old clipboard
    /// is not put back over it, and the user is told.
    #[test]
    fn a_paste_no_app_took_is_not_a_success() {
        let (result, trace) = dictate(
            |system| FakeSystem {
                outcome: LoanOutcome::NotRead,
                ..system
            },
            PasteMethod::ClipboardPaste,
        );

        assert_eq!(result.status, OutputStatus::PasteSkipped);
        assert!(!result.pasted, "a failed save must keep the recording");
        assert!(result.copied);
        assert!(
            result
                .message
                .starts_with("That app didn't take the paste."),
            "{}",
            result.message
        );
        assert!(!trace.contains(&"RestoreClipboardSnapshot".to_string()));
        assert_eq!(
            trace[trace.len() - 4..],
            [
                "WaitForRead",
                "scribe:app-state Ready",
                "scribe:output-completed",
                "notify Scribe didn't paste",
            ]
        );
    }

    /// The user moved on between the first check and the keystroke (a large
    /// clipboard takes time to save): no keys are sent, either way of
    /// inserting, and the text is left copied.
    #[test]
    fn the_window_is_checked_again_right_before_the_keys() {
        for (method, left_by) in [
            (PasteMethod::ClipboardPaste, "LeaveLentText"),
            (
                PasteMethod::DirectInsert,
                "SetPrivateClipboardText(\"hello\")",
            ),
        ] {
            let (result, trace) = dictate(
                |system| FakeSystem {
                    passes: 1,
                    front: Some(EDITOR),
                    ..system.blocking(PasteBlock::FocusChanged)
                },
                method.clone(),
            );

            assert_eq!(result.status, OutputStatus::PasteSkipped, "{method:?}");
            // With no window from a stop, the second check holds the paste to
            // the one the first check saw.
            let second = format!("PasteBlock({:?})", app(EDITOR));
            let at = trace.iter().position(|call| *call == second);
            let at = at.unwrap_or_else(|| panic!("no second check: {trace:?}"));
            assert_eq!(trace[at + 1], left_by, "{trace:?}");
            assert!(
                !trace
                    .iter()
                    .any(|call| call == "SendPasteShortcut" || call.starts_with("TypeText")),
                "{trace:?}"
            );
            assert!(!trace.contains(&"RestoreClipboardSnapshot".to_string()));
        }
    }

    /// A clipboard that can't be read can't be put back, so it is neither
    /// borrowed nor cleared: the text is typed. Typed line breaks press
    /// Enter, so text with any fails instead, and the user is told.
    #[test]
    fn an_unreadable_clipboard_is_left_alone() {
        let (result, trace) = dictate(
            |system| system.failing(Sys::SaveClipboardSnapshot),
            PasteMethod::ClipboardPaste,
        );
        assert_eq!(result.status, OutputStatus::Completed);
        assert_eq!(
            result.clipboard_preservation,
            ClipboardPreservation::Untouched
        );
        assert_eq!(result.clipboard_restored, None);
        assert!(trace.contains(&"TypeText(\"hello\")".to_string()));
        assert!(
            !trace
                .iter()
                .any(|call| call.contains("ClipboardText") || call.starts_with("Restore")),
            "{trace:?}"
        );

        let test = TestCore::new();
        let system = FakeSystem::new(&test.host).failing(Sys::SaveClipboardSnapshot);
        let error = paste_text_in(&test.core, &system, "one\ntwo", None).unwrap_err();
        assert_eq!(error.code, "clipboard_unavailable");
        let calls = system.calls();
        assert_eq!(calls.last(), Some(&Sys::SaveClipboardSnapshot), "{calls:?}");

        // One at the very end presses Enter just the same.
        let transcript = Transcript {
            text: "send\n".to_string(),
            ..hello()
        };
        let mode = OutputMode::AutoPaste;
        assert!(paste_without_the_clipboard(&system, &transcript, mode, None).is_err());
        assert_eq!(system.calls(), calls, "nothing was typed");
        test.core.shutdown();
    }

    /// Everything the paths put on the clipboard or type for `text`, with a
    /// terminal in front or not.
    fn sent_texts(text: &str, terminal: bool, run: OutputRun) -> Vec<String> {
        let test = TestCore::new();
        to_ready(test.core.backend());
        let system = FakeSystem {
            terminal,
            ..FakeSystem::new(&test.host)
        };
        run(&test.core, &system, text).unwrap();
        let sent = system.calls().into_iter().filter_map(|call| match call {
            Sys::TypeText(text) | Sys::LendClipboardText(text) | Sys::SetClipboardText(text) => {
                Some(text)
            }
            _ => None,
        });
        let sent = sent.collect();
        test.core.shutdown();
        sent
    }

    type OutputRun = fn(&Core, &FakeSystem, &str) -> Result<OutputResult, CommandError>;

    fn rewritten(
        core: &Core,
        system: &FakeSystem,
        text: &str,
    ) -> Result<OutputResult, CommandError> {
        paste_text_in(core, system, text, None)
    }

    fn rewritten_typed(
        core: &Core,
        system: &FakeSystem,
        text: &str,
    ) -> Result<OutputResult, CommandError> {
        let mut settings = core.backend().db()?.get_settings()?;
        settings.paste_method = PasteMethod::DirectInsert;
        core.backend().db()?.save_settings(&settings)?;
        paste_text_in(core, system, text, None)
    }

    fn copied_and_pasted(
        core: &Core,
        system: &FakeSystem,
        text: &str,
    ) -> Result<OutputResult, CommandError> {
        let transcript = Transcript::new_last_buffer(text, None, None, None).unwrap();
        copy_and_paste_transcript_text(core, system, &transcript, None, true)
    }

    /// A line break pasted or typed into a terminal can run what came before
    /// it, so the text goes in as one line there, as a dictation always is.
    /// Every other app gets it as it was written.
    #[test]
    fn line_breaks_never_reach_a_terminal() {
        let text = "cd /tmp\r\n  rm \"a  b\"\n\nls\r";
        let line = "cd /tmp rm \"a  b\" ls";
        let runs: [(&str, OutputRun); 2] = [("pasted", rewritten), ("typed", rewritten_typed)];
        for (name, run) in runs {
            assert_eq!(sent_texts(text, true, run), [line], "{name}");
            assert_eq!(sent_texts(text, false, run), [text], "{name}");
        }
        // Copy + Paste keeps the text on the clipboard as it is until the
        // paste, which goes to the window that is in front by then.
        assert_eq!(sent_texts(text, true, copied_and_pasted), [text, line]);
        assert_eq!(sent_texts(text, false, copied_and_pasted), [text]);
        // Text of one line is not touched.
        assert_eq!(sent_texts(" a  b ", true, rewritten), [" a  b "]);
    }

    /// The user moves on while the one line for the terminal settles on the
    /// clipboard: no keys are sent, and the text stays there as it was
    /// written, as when the paste is held back before.
    #[test]
    fn a_window_change_before_a_terminals_copy_and_paste_holds_it_back() {
        let test = TestCore::new();
        to_ready(test.core.backend());
        let block = PasteBlock::FocusChanged;
        let front = PasteTarget {
            window: 7,
            process_id: 70,
        };
        let system = FakeSystem {
            terminal: true,
            front: Some(front),
            passes: 1,
            ..FakeSystem::new(&test.host).blocking(block)
        };
        let result = copied_and_pasted(&test.core, &system, "one\ntwo").unwrap();
        assert_eq!(result.status, OutputStatus::PasteSkipped);
        assert!(!result.pasted);
        assert_eq!(
            system.calls(),
            [
                Sys::SetClipboardText("one\ntwo".into()),
                Sys::EnsureForeignFocus,
                Sys::PasteBlock(None),
                Sys::SetClipboardText("one two".into()),
                Sys::PasteBlock(Some(StopTarget::App(front))),
                Sys::SetClipboardText("one\ntwo".into()),
            ]
        );
        test.core.shutdown();
    }

    #[test]
    fn a_paste_hotkey_that_stays_down_copies_instead() {
        let (result, trace) = dictate(
            |system| FakeSystem {
                key_held: true,
                ..system
            },
            PasteMethod::ClipboardPaste,
        );
        assert_eq!(result.status, OutputStatus::PasteSkipped);
        assert!(result.message.starts_with("The paste hotkey"));
        assert!(!trace.contains(&"SendPasteShortcut".to_string()));
        assert!(trace.contains(&"SetPrivateClipboardText(\"hello\")".to_string()));
    }

    /// The window a dictation stopped in reaches the paste check of both
    /// paste paths, and is taken once whatever the mode, so a copy does not
    /// leave it for a later dictation.
    #[test]
    fn a_dictation_checks_its_paste_against_the_window_it_stopped_in() {
        for (output_mode, checked) in [
            (OutputMode::AutoPaste, true),
            (OutputMode::CopyAndPaste, true),
            (OutputMode::CopyClipboard, false),
        ] {
            let test = TestCore::new();
            to_ready(test.core.backend());
            test.core.backend().set_paste_target(app(EDITOR));
            let system = FakeSystem::new(&test.host);

            handle_transcription_output_in(
                &test.core,
                &system,
                &hello(),
                &settings(output_mode.clone(), PasteMethod::ClipboardPaste),
            )
            .unwrap()
            .unwrap();

            let checks = system
                .calls()
                .into_iter()
                .filter(|call| matches!(call, Sys::PasteBlock(_)))
                .collect::<Vec<_>>();
            assert_eq!(!checks.is_empty(), checked, "{output_mode:?}");
            assert!(
                checks
                    .iter()
                    .all(|check| *check == Sys::PasteBlock(app(EDITOR))),
                "{output_mode:?}: {checks:?}"
            );
            assert_eq!(test.core.backend().take_paste_target(), None);
            test.core.shutdown();
        }
    }

    /// A stop with no app in front (the desktop, the taskbar, nothing
    /// readable): both paste paths leave the text on the clipboard with the
    /// notice, and bring no window forward first.
    #[test]
    fn a_stop_with_no_app_in_front_copies_and_brings_nothing_forward() {
        for pinned in [StopTarget::NotAnApp, StopTarget::Unknown] {
            for output_mode in [OutputMode::AutoPaste, OutputMode::CopyAndPaste] {
                let test = TestCore::new();
                to_ready(test.core.backend());
                test.core.backend().set_paste_target(Some(pinned));
                let system = FakeSystem::new(&test.host);

                let result = handle_transcription_output_in(
                    &test.core,
                    &system,
                    &hello(),
                    &settings(output_mode.clone(), PasteMethod::ClipboardPaste),
                )
                .unwrap()
                .unwrap();

                let case = format!("{pinned:?}, {output_mode:?}");
                assert_eq!(result.status, OutputStatus::PasteSkipped, "{case}");
                assert!(!result.pasted, "{case}");
                assert!(result.message.starts_with("No app was in front"), "{case}");
                let calls = system.calls();
                assert!(
                    !calls.iter().any(|call| matches!(
                        call,
                        Sys::EnsureForeignFocus | Sys::PasteBlock(_) | Sys::SendPasteShortcut
                    )),
                    "{case}: {calls:?}"
                );
                assert!(
                    calls.iter().any(|call| matches!(
                        call,
                        Sys::SetPrivateClipboardText(_) | Sys::SetClipboardText(_)
                    )),
                    "{case}: the text is not on the clipboard: {calls:?}"
                );
                test.core.shutdown();
            }
        }
    }

    fn output_with(
        system: impl FnOnce(&Arc<RecordingHost>) -> FakeSystem,
        pinned: StopTarget,
        output_mode: OutputMode,
    ) -> (OutputResult, Vec<Sys>, usize) {
        let test = TestCore::new();
        to_ready(test.core.backend());
        test.core.backend().set_paste_target(Some(pinned));
        let system = system(&test.host);
        let result = handle_transcription_output_in(
            &test.core,
            &system,
            &hello(),
            &settings(output_mode, PasteMethod::ClipboardPaste),
        )
        .unwrap()
        .unwrap();
        test.core.shutdown();
        (result, system.calls(), system.times_prepared())
    }

    /// On Wayland, getting the paste ready can show the portal's permission
    /// dialog: only a paste that will go ahead gets that far, never a stop
    /// that found no app or a system that can't paste at all.
    #[test]
    fn the_paste_is_got_ready_only_when_it_will_go_ahead() {
        for output_mode in [OutputMode::AutoPaste, OutputMode::CopyAndPaste] {
            for (pinned, ready) in [
                (StopTarget::NotAnApp, 0),
                (StopTarget::Unknown, 0),
                (StopTarget::Untracked, 1),
                (StopTarget::App(EDITOR), 1),
            ] {
                let (_, _, prepared) = output_with(FakeSystem::new, pinned, output_mode.clone());
                assert_eq!(prepared, ready, "{pinned:?}, {output_mode:?}");
            }
            let (_, _, prepared) = output_with(
                |host| FakeSystem::new(host).unable_to_paste("No portal."),
                StopTarget::Untracked,
                output_mode.clone(),
            );
            assert_eq!(prepared, 0, "a system that can't paste, {output_mode:?}");
        }
    }

    /// A system that can't tell windows apart (Linux on Wayland through the
    /// portal) pastes as before: the focus guard runs, and the paste goes.
    #[test]
    fn a_stop_on_a_system_that_cant_tell_windows_still_pastes() {
        for output_mode in [OutputMode::AutoPaste, OutputMode::CopyAndPaste] {
            let (result, calls, _) =
                output_with(FakeSystem::new, StopTarget::Untracked, output_mode.clone());
            assert!(result.pasted, "{output_mode:?}: {result:?}");
            assert!(
                calls.contains(&Sys::PasteBlock(Some(StopTarget::Untracked))),
                "{output_mode:?}: {calls:?}"
            );
            assert!(
                calls.contains(&Sys::SendPasteShortcut),
                "{output_mode:?}: {calls:?}"
            );
        }
    }

    /// A system that can't paste at all says so, whatever the stop found:
    /// its reason, not "no app was in front", and no window brought forward.
    #[test]
    fn a_system_that_cant_paste_gives_its_own_reason_first() {
        const REASON: &str = "Scribe can't paste into Wayland apps yet.";
        for pinned in [
            StopTarget::Unknown,
            StopTarget::NotAnApp,
            StopTarget::Untracked,
        ] {
            for output_mode in [OutputMode::AutoPaste, OutputMode::CopyAndPaste] {
                let (result, calls, _) = output_with(
                    |host| FakeSystem::new(host).unable_to_paste(REASON),
                    pinned,
                    output_mode.clone(),
                );
                let case = format!("{pinned:?}, {output_mode:?}");
                assert_eq!(result.status, OutputStatus::PasteSkipped, "{case}");
                assert!(result.message.starts_with(REASON), "{case}: {result:?}");
                assert!(
                    !calls.iter().any(|call| matches!(
                        call,
                        Sys::EnsureForeignFocus | Sys::PasteBlock(_) | Sys::SendPasteShortcut
                    )),
                    "{case}: {calls:?}"
                );
            }
        }
    }

    /// The selected-text transform pastes with events off: whether the paste
    /// lands or fails, no start, no outcome and no notification is sent.
    #[test]
    fn the_transform_paste_announces_no_outcome() {
        for (failing, expected) in [
            (
                None,
                vec![
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "PasteBlock(None)",
                    "SaveClipboardSnapshot",
                    "LendClipboardText(\"rewritten\")",
                    "PasteBlock(None)",
                    "KeysNext",
                    "SendPasteShortcut",
                    "WaitForRead",
                    "RestoreClipboardSnapshot",
                    "scribe:app-state Ready",
                ],
            ),
            (
                Some(Sys::EnsureForeignFocus),
                vec![
                    "scribe:app-state Pasting",
                    "EnsureForeignFocus",
                    "scribe:app-state Ready",
                ],
            ),
        ] {
            let test = TestCore::new();
            to_ready(test.core.backend());
            let system = FakeSystem::new(&test.host);
            let system = match failing.clone() {
                Some(call) => system.failing(call),
                None => system,
            };

            let result = paste_text_in(&test.core, &system, "rewritten", None);

            assert_eq!(result.is_err(), failing.is_some());
            assert_eq!(trace(&test.host, &system), expected, "{failing:?}");
            assert!(test.host.calls().is_empty(), "no notification");
            test.core.shutdown();
        }

        // Even a paste held back raises no notification.
        let test = TestCore::new();
        let system = FakeSystem::new(&test.host).blocking(PasteBlock::Elevated);
        let result = paste_text_in(&test.core, &system, "rewritten", None).unwrap();
        assert_eq!(result.status, OutputStatus::PasteSkipped);
        assert_eq!(
            trace(&test.host, &system),
            [
                "EnsureForeignFocus",
                "PasteBlock(None)",
                "SetPrivateClipboardText(\"rewritten\")",
            ]
        );
        test.core.shutdown();
    }

    /// All three output paths announce `scribe:output-started` only when
    /// events are on, next to their outcome: with `emit_events` false there
    /// is no start and no failure; with it true, exactly one of each.
    #[test]
    fn output_started_follows_emit_events_on_every_path() {
        type Run = fn(&TestCore, &FakeSystem, bool) -> Result<OutputResult, CommandError>;
        let paths: [(&str, Run); 3] = [
            ("paste", |test, system, emit| {
                paste_transcript_text(
                    &test.core,
                    system,
                    &hello(),
                    PasteMethod::DirectInsert,
                    None,
                    None,
                    emit,
                )
            }),
            ("copy", |test, system, emit| {
                copy_transcript_text(
                    test.host.as_ref(),
                    system,
                    &hello(),
                    OutputMode::CopyClipboard,
                    emit,
                )
            }),
            ("copy and paste", |test, system, emit| {
                copy_and_paste_transcript_text(&test.core, system, &hello(), None, emit)
            }),
        ];

        for (name, run) in paths {
            for emit in [false, true] {
                let test = TestCore::new();
                to_ready(test.core.backend());
                // Fail the first step of each path so a failure is announced.
                let failing = if name == "paste" {
                    Sys::TypeText(String::new())
                } else {
                    Sys::SetClipboardText(String::new())
                };
                let system = FakeSystem::new(&test.host).failing(failing);

                assert!(run(&test, &system, emit).is_err(), "{name}");

                let trace = trace(&test.host, &system);
                let events = |event: &str| trace.iter().filter(|line| *line == event).count();
                let want = usize::from(emit);
                assert_eq!(events("scribe:output-started"), want, "{name} emit={emit}");
                assert_eq!(events("scribe:output-failed"), want, "{name} emit={emit}");
                test.core.shutdown();
            }
        }
    }

    /// Pasting or copying a transcript the user picked announces its
    /// outcome, and outside Ready the state is left alone.
    #[test]
    fn a_picked_transcript_is_pasted_or_copied_and_announced() {
        let test = TestCore::new();
        let transcript = hello();
        {
            let db = test.core.backend().db().unwrap();
            db.save_settings(&settings(OutputMode::AutoPaste, PasteMethod::DirectInsert))
                .unwrap();
            db.save_last_transcript(&transcript).unwrap();
        }
        let host = test.host.as_ref();
        let system = FakeSystem::new(&test.host);

        let pasted = paste_last_in(&test.core, &system).unwrap();
        let pasted_again = paste_saved_in(&test.core, &system, &transcript.id).unwrap();
        let copied = copy_last(test.core.backend(), host, &system).unwrap();
        let copied_again = copy_saved(test.core.backend(), host, &system, &transcript.id).unwrap();

        for result in [&pasted, &pasted_again] {
            assert_eq!(result.paste_method, Some(PasteMethod::DirectInsert));
            assert_eq!(
                result.clipboard_preservation,
                ClipboardPreservation::Untouched
            );
        }
        for result in [&copied, &copied_again] {
            assert_eq!(result.action, OutputAction::CopyClipboard);
            assert_eq!(
                result.clipboard_preservation,
                ClipboardPreservation::ReplacedWithTranscript
            );
        }
        let paste = [
            "scribe:output-started",
            "EnsureForeignFocus",
            "PasteBlock(None)",
            "PasteBlock(None)",
            "TypeText(\"hello\")",
            "scribe:output-completed",
        ];
        let copy = [
            "scribe:output-started",
            "SetClipboardText(\"hello\")",
            "scribe:output-completed",
        ];
        assert_eq!(
            trace(host, &system),
            [&paste[..], &paste[..], &copy[..], &copy[..]].concat()
        );
        assert_eq!(status(test.core.backend()), AppStatus::Idle);
        test.core.shutdown();
    }

    /// An entry with a recording, saved to History or only to the buffer.
    fn recorded(test: &TestCore, text: &str, history: bool) -> Transcript {
        let state = test.core.backend();
        let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
        let clip = state.dirs().clips().join(format!("{}.wav", entry.id));
        std::fs::create_dir_all(state.dirs().clips()).unwrap();
        std::fs::write(&clip, format!("RIFF {text}")).unwrap();
        entry.audio_path = Some(clip.to_string_lossy().into_owned());
        let db = state.db().unwrap();
        db.save_last_transcript_with_history(&entry, history)
            .unwrap();
        entry
    }

    fn voice_files(test: &TestCore) -> usize {
        let root = test.core.backend().dirs().cache_dir.join("voice-files");
        let mut folders = vec![root];
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else {
                    files += 1;
                }
            }
        }
        files
    }

    /// A dictation output as voice, with its recording still where it was
    /// made: what it came to, and the system's calls.
    fn sent_as_voice(
        test: &TestCore,
        system: &FakeSystem,
        mode: OutputMode,
        kept: bool,
    ) -> Option<OutputResult> {
        let settings = settings(mode, PasteMethod::ClipboardPaste);
        output_as_voice(test, system, &settings, kept).unwrap()
    }

    fn output_as_voice(
        test: &TestCore,
        system: &FakeSystem,
        settings: &AppSettings,
        kept: bool,
    ) -> Result<Option<OutputResult>, CommandError> {
        to_ready(test.core.backend());
        let recording = test.core.backend().dirs().cache_dir.join("made.wav");
        std::fs::create_dir_all(recording.parent().unwrap()).unwrap();
        std::fs::write(&recording, "RIFF voice").unwrap();
        let mut transcript = hello();
        transcript.duration_ms = Some(12_000);
        let voice = if kept {
            Voice::Recording(&recording)
        } else {
            Voice::NotKept
        };
        let result = output_in(&test.core, system, &transcript, settings, Some(voice));
        assert!(recording.is_file(), "the dictation still needs its own");
        result
    }

    fn voice_events(test: &TestCore) -> Vec<VoiceSendEvent> {
        let events = test.host.events().into_iter();
        let events = events.filter_map(|event| match event {
            CoreEvent::VoiceSend(event) => Some(event),
            _ => None,
        });
        events.collect()
    }

    #[test]
    fn a_voice_is_pasted_as_a_file_and_the_clipboard_comes_back() {
        for mode in [OutputMode::AutoPaste, OutputMode::CopyAndPaste] {
            let test = TestCore::new();
            let system = FakeSystem::new(&test.host);
            let result = sent_as_voice(&test, &system, mode, true).unwrap();
            assert_eq!(result.action, OutputAction::PasteAudio);
            assert!(result.pasted && !result.copied);
            assert_eq!(result.clipboard_restored, Some(true));
            let calls = trace(&test.host, &system);
            let expected = [
                "scribe:app-state Pasting",
                // No held Shift may turn Ctrl+V into Ctrl+Shift+V.
                "WaitForModifierRelease",
                "EnsureForeignFocus",
                "PasteBlock(None)",
                "SaveClipboardSnapshot",
                "LendClipboardFile(\"hello.wav\")",
                "scribe:output-started",
                "PasteBlock(None)",
                "KeysNext",
                "SendPasteShortcut",
                "WaitForFileRead",
                "RestoreClipboardSnapshot",
                "scribe:voice-send",
                "scribe:output-completed",
                "scribe:app-state Ready",
            ];
            assert_eq!(calls, expected);
            assert!(matches!(
                voice_events(&test)[..],
                [VoiceSendEvent::Sent {
                    duration_ms: 12_000,
                    bytes: 10,
                    ..
                }]
            ));
            test.core.shutdown();
        }
    }

    type Change = fn(&mut FakeSystem);

    /// Whatever keeps the voice from arriving, the text does, once, and
    /// Scribe says why before it. The user's clipboard is back by then.
    #[test]
    fn a_voice_that_cannot_be_sent_goes_out_as_text() {
        let shortcut = || Sys::SendPasteShortcut;
        let cases: [(&str, Change, bool, NoVoice); 10] = [
            ("no recording kept", |_| {}, false, NoVoice::NotKept),
            ("a terminal", |s| s.terminal = true, true, NoVoice::Terminal),
            (
                "not read",
                |s| s.file_outcome = LoanOutcome::NotRead,
                true,
                NoVoice::NotTaken,
            ),
            (
                "read by another program",
                |s| s.file_outcome = LoanOutcome::ReadByAnother,
                true,
                NoVoice::Unsure,
            ),
            (
                "something newer copied",
                |s| s.file_outcome = LoanOutcome::Replaced,
                true,
                NoVoice::Unsure,
            ),
            (
                "not observed",
                |s| s.file_outcome = LoanOutcome::Unobserved,
                true,
                NoVoice::Unsure,
            ),
            (
                "the clipboard can't be saved",
                |s| s.fail(Sys::SaveClipboardSnapshot, 1),
                true,
                NoVoice::ClipboardInUse,
            ),
            (
                "the clipboard can't be taken",
                |s| s.fail(Sys::LendClipboardFile(String::new()), 1),
                true,
                NoVoice::ClipboardInUse,
            ),
            (
                "the clipboard is cleared, and refuses the file",
                |s| {
                    s.fail(Sys::LendClipboardFile(String::new()), 1);
                    s.failed_write_leaves = Some("");
                },
                true,
                NoVoice::ClipboardInUse,
            ),
            // A folder in the way of the voice files: no file is made.
            ("no file", |_| {}, true, NoVoice::Failed),
        ];
        for (name, change, kept, why) in cases {
            let test = TestCore::new();
            let mut system = FakeSystem::new(&test.host);
            change(&mut system);
            if name == "no file" {
                let cache = &test.core.backend().dirs().cache_dir;
                std::fs::create_dir_all(cache).unwrap();
                std::fs::write(cache.join("voice-files"), "in the way").unwrap();
            }
            let result = sent_as_voice(&test, &system, OutputMode::AutoPaste, kept).unwrap();
            assert_eq!(result.action, OutputAction::Paste, "{name}");
            assert!(result.pasted, "{name}");
            let calls = system.calls();
            let texts = calls
                .iter()
                .filter(|call| matches!(call, Sys::LendClipboardText(text) if text == "hello"));
            assert_eq!(texts.count(), 1, "{name}");
            // What the user copied meanwhile is not overwritten.
            let newer = system.file_outcome == LoanOutcome::Replaced;
            let left = if newer { NEWER } else { COPIED };
            assert_eq!(system.on_clipboard(), left, "{name}");
            let file = calls
                .iter()
                .position(|call| matches!(call, Sys::LendClipboardFile(_)));
            if let Some(file) = file {
                let restored = calls[file..]
                    .iter()
                    .position(|call| *call == Sys::RestoreClipboardSnapshot)
                    .unwrap();
                let text = calls[file..]
                    .iter()
                    .position(|call| matches!(call, Sys::LendClipboardText(_)))
                    .unwrap();
                let not_taken = name == "the clipboard can't be taken";
                assert_eq!(restored < text, !newer && !not_taken, "{name}");
            }
            if why == NoVoice::Terminal || why == NoVoice::NotKept {
                assert_eq!(file, None, "{name}");
                let keys = calls.iter().filter(|call| **call == shortcut());
                assert_eq!(keys.count(), 1, "{name}");
            }
            let events = voice_events(&test);
            assert!(
                matches!(events[..], [VoiceSendEvent::TextInstead { why: said, .. }] if said == why),
                "{name}: {events:?}"
            );
            let all = test.host.events();
            let completed = all
                .iter()
                .filter(|event| matches!(event, CoreEvent::OutputCompleted(_)));
            assert_eq!(completed.count(), 1, "{name}");
            test.core.shutdown();
        }
    }

    /// An entry with a recording, as one made `ago` seconds ago is saved.
    fn saved(test: &TestCore, text: &str, ago: i64, is_note: bool) -> Transcript {
        let mut entry = hello();
        entry.text = text.to_string();
        let clips = test.core.backend().dirs().clips();
        let clip = clips.join(format!("{}.wav", entry.id));
        std::fs::create_dir_all(&clips).unwrap();
        std::fs::write(&clip, format!("RIFF {text}")).unwrap();
        entry.audio_path = Some(clip.to_string_lossy().into_owned());
        entry.created_at = chrono::Utc::now() - chrono::Duration::seconds(ago);
        entry.duration_ms = Some(3_000);
        entry.is_note = is_note;
        let db = test.core.backend().db().unwrap();
        if is_note {
            db.save_note_transcript(&entry).unwrap();
        } else {
            db.save_last_transcript(&entry).unwrap();
        }
        drop(db);
        entry
    }

    /// Paste Last Audio sends the recording of whatever was recorded last, and
    /// Paste Last Note the newest note's text; neither changes what Paste Last
    /// Transcript has.
    #[test]
    fn the_last_audio_and_the_last_note_paste_again() {
        let test = TestCore::new();
        let nothing = |error: CommandError| error.code;
        let system = FakeSystem::new(&test.host);
        let error = paste_last_audio_in(&test.core, &system).unwrap_err();
        assert_eq!(nothing(error), "last_recording_missing");
        let error = paste_last_note_in(&test.core, &system).unwrap_err();
        assert_eq!(nothing(error), "last_note_missing");

        saved(&test, "older note", 40, true);
        saved(&test, "the note", 30, true);
        saved(&test, "the dictation", 20, false);
        {
            let db = test.core.backend().db().unwrap();
            db.save_last_transcript(&hello()).unwrap();
        }
        let usage = || {
            let stats = crate::usage_stats::read(&test.core).unwrap();
            (stats.totals, stats.app_names)
        };
        let counted = usage();
        assert!(!counted.0.is_empty());
        // The buffer's `hello` has no recording of its own and is newer.
        let system = FakeSystem::new(&test.host);
        let result = paste_last_audio_in(&test.core, &system).unwrap();
        assert_eq!(result.action, OutputAction::Paste);
        assert_eq!(system.on_clipboard(), COPIED);
        assert!(matches!(
            voice_events(&test)[..],
            [VoiceSendEvent::TextInstead {
                why: NoVoice::Gone,
                ..
            }]
        ));

        // A note made last is what was recorded last.
        let note = saved(&test, "newest note", 0, true);
        let db_last = || {
            let db = test.core.backend().db().unwrap();
            db.last_recorded().unwrap().unwrap().id
        };
        assert_eq!(db_last(), note.id);
        let system = FakeSystem::new(&test.host);
        let result = paste_last_audio_in(&test.core, &system).unwrap();
        assert_eq!(result.action, OutputAction::PasteAudio);
        assert!(system
            .calls()
            .contains(&Sys::LendClipboardFile("newest note.wav".into())));

        let system = FakeSystem::new(&test.host);
        let result = paste_last_note_in(&test.core, &system).unwrap();
        assert_eq!(result.action, OutputAction::Paste);
        assert!(system
            .calls()
            .contains(&Sys::LendClipboardText("newest note".into())));
        let system = FakeSystem::new(&test.host);
        paste_last_in(&test.core, &system).unwrap();
        assert!(system
            .calls()
            .contains(&Sys::LendClipboardText("hello".into())));
        // It is no new dictation, nor another use of an app.
        assert_eq!(usage(), counted);
        test.core.shutdown();
    }

    /// Where the audio can't go, the text does, once, and Scribe says why.
    #[test]
    fn the_last_audio_goes_out_as_text_where_it_must() {
        let cases: [(&str, Change, NoVoice); 4] = [
            ("a terminal", |s| s.terminal = true, NoVoice::Terminal),
            (
                "not read",
                |s| s.file_outcome = LoanOutcome::NotRead,
                NoVoice::NotTaken,
            ),
            ("deleted", |_| {}, NoVoice::Gone),
            ("not kept", |_| {}, NoVoice::NotKept),
        ];
        for (name, change, why) in cases {
            let test = TestCore::new();
            let entry = saved(&test, "the words", 5, false);
            if why == NoVoice::Gone || why == NoVoice::NotKept {
                std::fs::remove_file(entry.audio_path.as_ref().unwrap()).unwrap();
            }
            {
                let db = test.core.backend().db().unwrap();
                let mut settings = db.get_settings().unwrap();
                settings.save_audio_clips = why != NoVoice::NotKept;
                db.save_settings(&settings).unwrap();
            }
            let mut system = FakeSystem::new(&test.host);
            change(&mut system);
            let result = paste_last_audio_in(&test.core, &system).unwrap();
            assert_eq!(result.action, OutputAction::Paste, "{name}");
            let calls = system.calls().into_iter();
            let texts = calls
                .filter(|call| matches!(call, Sys::LendClipboardText(text) if text == "the words"));
            assert_eq!(texts.count(), 1, "{name}");
            assert_eq!(system.on_clipboard(), COPIED, "{name}");
            let events = voice_events(&test);
            assert!(
                matches!(events[..], [VoiceSendEvent::TextInstead { why: said, .. }] if said == why),
                "{name}: {events:?}"
            );
            test.core.shutdown();
        }
    }

    /// The text that follows a voice no app took, on a system changed like
    /// this: what it came to, and the system after it.
    fn text_after_a_voice(
        settings: &AppSettings,
        change: impl FnOnce(&mut FakeSystem),
    ) -> (Result<OutputResult, CommandError>, FakeSystem) {
        let test = TestCore::new();
        let mut system = FakeSystem::new(&test.host);
        system.file_outcome = LoanOutcome::NotRead;
        change(&mut system);
        let result = output_as_voice(&test, &system, settings, true);
        test.core.shutdown();
        (result.map(Option::unwrap), system)
    }

    /// The clipboard could not be put back after the voice. It is with the
    /// text, which never takes what the voice left there for the user's.
    #[test]
    fn a_clipboard_a_voice_could_not_put_back_comes_back_with_the_text() {
        use ClipboardPreservation::{RestoredAfterPaste, Untouched};
        let paste = settings(OutputMode::AutoPaste, PasteMethod::ClipboardPaste);
        let typed = settings(OutputMode::AutoPaste, PasteMethod::DirectInsert);
        let copied = settings(OutputMode::CopyAndPaste, PasteMethod::ClipboardPaste);
        let cases: [(&str, &AppSettings, Change, Option<ClipboardPreservation>); 6] = [
            ("pasted", &paste, |_| {}, Some(RestoredAfterPaste)),
            (
                "pasted, once the clipboard was cleared and refused the user's",
                &paste,
                |s| s.failed_write_leaves = Some(""),
                Some(RestoredAfterPaste),
            ),
            ("typed", &typed, |_| {}, Some(Untouched)),
            (
                "typed, as the clipboard is still held",
                &paste,
                |s| s.fail(Sys::LendClipboardText(String::new()), usize::MAX),
                Some(Untouched),
            ),
            (
                "could not be typed",
                &typed,
                |s| s.fail(Sys::TypeText(String::new()), usize::MAX),
                None,
            ),
            (
                "could not be copied",
                &copied,
                |s| s.fail(Sys::SetClipboardText(String::new()), usize::MAX),
                None,
            ),
        ];
        for (name, settings, change, preservation) in cases {
            let (result, system) = text_after_a_voice(settings, |s| {
                s.fail(Sys::RestoreClipboardSnapshot, 1);
                change(s);
            });
            assert_eq!(system.on_clipboard(), COPIED, "{name}");
            assert_eq!(system.count(&Sys::SaveClipboardSnapshot), 1, "{name}");
            let sent = result.ok().inspect(|result| {
                assert!(result.pasted, "{name}");
                assert_eq!(result.status, OutputStatus::Completed, "{name}");
            });
            let said = sent.map(|result| result.clipboard_preservation);
            assert_eq!(said, preservation, "{name}");
        }
    }

    /// The clipboard never comes back, and Scribe says so: a pasted text is
    /// still on it, and after a typed one the voice's file.
    #[test]
    fn a_clipboard_that_does_not_come_back_after_a_voice_is_reported() {
        for (method, left) in [
            (PasteMethod::ClipboardPaste, "hello"),
            (PasteMethod::DirectInsert, "hello.wav"),
        ] {
            let settings = settings(OutputMode::AutoPaste, method);
            let (result, system) = text_after_a_voice(&settings, |s| {
                s.fail(Sys::RestoreClipboardSnapshot, usize::MAX)
            });
            let result = result.unwrap();
            assert_eq!(system.on_clipboard(), left);
            assert_eq!(result.status, OutputStatus::ClipboardRestoreFailed);
            assert_eq!(
                result.clipboard_preservation,
                ClipboardPreservation::RestoreFailed
            );
            assert_eq!(result.clipboard_restored, Some(false));
            assert_eq!(
                result.clipboard_restore_error.as_deref(),
                Some("RestoreClipboardSnapshot failed.")
            );
            assert!(result.pasted, "the text did arrive");
            assert_eq!(result.copied, left == "hello");
            let events = system.host.events().into_iter();
            let announced = events.filter(|event| event.name() == "scribe:output-completed");
            let announced: Vec<_> = announced.map(|event| event.payload()).collect();
            assert_eq!(announced, [serde_json::to_value(&result).unwrap()]);
        }
    }

    /// Neither what the user copied while Scribe waited for the clipboard, nor
    /// the text in the mode that leaves it there, is replaced by what was on
    /// the clipboard before the voice.
    #[test]
    fn what_a_voice_could_not_put_back_never_replaces_something_newer() {
        for (mode, method, newer, left) in [
            (
                OutputMode::AutoPaste,
                PasteMethod::ClipboardPaste,
                Some(NEWER),
                NEWER,
            ),
            (
                OutputMode::AutoPaste,
                PasteMethod::DirectInsert,
                Some(NEWER),
                NEWER,
            ),
            (
                OutputMode::CopyAndPaste,
                PasteMethod::ClipboardPaste,
                None,
                "hello",
            ),
        ] {
            let (result, system) = text_after_a_voice(&settings(mode, method), |s| {
                s.fail(Sys::RestoreClipboardSnapshot, 1);
                s.failed_write_leaves = newer;
            });
            assert_eq!(result.unwrap().status, OutputStatus::Completed);
            assert_eq!(system.on_clipboard(), left);
        }
    }

    /// The paste keys can't be sent once the file is lent: the clipboard is
    /// back before the text. When the text meets the same, that is the one
    /// failure Scribe announces.
    #[test]
    fn a_voice_whose_keys_cannot_be_sent_gives_the_clipboard_back() {
        let paste = settings(OutputMode::AutoPaste, PasteMethod::ClipboardPaste);
        let (result, system) = text_after_a_voice(&paste, |s| s.fail(Sys::SendPasteShortcut, 1));
        assert!(result.unwrap().pasted);
        assert_eq!(system.on_clipboard(), COPIED);
        let calls = system.calls();
        let file = calls
            .iter()
            .position(|call| matches!(call, Sys::LendClipboardFile(_)))
            .unwrap();
        assert_eq!(
            calls[file + 1..file + 6],
            [
                Sys::PasteBlock(None),
                Sys::KeysNext,
                Sys::SendPasteShortcut,
                Sys::WaitForFileRead,
                Sys::RestoreClipboardSnapshot,
            ]
        );
        assert_eq!(system.count(&Sys::LendClipboardText(String::new())), 1);

        // Another program has the clipboard just then, or the user copied
        // something.
        let changes: [(Change, &str); 2] = [
            (|s| s.fail(Sys::RestoreClipboardSnapshot, 1), COPIED),
            (|s| s.file_outcome = LoanOutcome::Replaced, NEWER),
        ];
        for (change, left) in changes {
            let (result, system) = text_after_a_voice(&paste, |s| {
                s.fail(Sys::SendPasteShortcut, 1);
                change(s);
            });
            assert!(result.unwrap().pasted);
            assert_eq!(system.on_clipboard(), left);
        }

        let (result, system) =
            text_after_a_voice(&paste, |s| s.fail(Sys::SendPasteShortcut, usize::MAX));
        assert_eq!(result.unwrap_err().message, "SendPasteShortcut failed.");
        assert_eq!(system.on_clipboard(), COPIED);
        let events = system.host.events();
        let named = |name| events.iter().filter(|event| event.name() == name).count();
        assert_eq!(named("scribe:output-failed"), 1);
        assert_eq!(named("scribe:voice-send"), 0);
    }

    /// No paste can go ahead: nothing is pressed for the voice either, and the
    /// text is copied and says so as always.
    #[test]
    fn a_voice_never_goes_to_another_window() {
        for passes in [0, 1] {
            let test = TestCore::new();
            let mut system = FakeSystem::new(&test.host).blocking(PasteBlock::FocusChanged);
            system.passes = passes;
            let result = sent_as_voice(&test, &system, OutputMode::AutoPaste, true).unwrap();
            assert_eq!(result.status, OutputStatus::PasteSkipped);
            assert!(result.copied);
            let calls = system.calls();
            assert!(!calls.contains(&Sys::SendPasteShortcut), "{passes}");
            assert!(voice_events(&test).is_empty());
            test.core.shutdown();
        }
    }

    /// Modes that paste nothing are not changed by Shift.
    #[test]
    fn a_dictation_that_is_only_copied_or_saved_is_no_voice() {
        let test = TestCore::new();
        let system = FakeSystem::new(&test.host);
        assert!(sent_as_voice(&test, &system, OutputMode::SaveOnly, true).is_none());
        let copied = sent_as_voice(&test, &system, OutputMode::CopyClipboard, true).unwrap();
        assert_eq!(copied.action, OutputAction::CopyClipboard);
        assert_eq!(system.calls(), [Sys::SetClipboardText("hello".into())]);
        assert!(voice_events(&test).is_empty());
        test.core.shutdown();
    }

    #[test]
    fn with_the_pill_off_a_notification_says_why_text_was_sent() {
        for pill in [true, false] {
            let test = TestCore::new();
            let settings = AppSettings {
                show_floating_pill: pill,
                ..AppSettings::default()
            };
            let host = test.host.as_ref();
            tell_text_instead(host, &hello(), &settings, Some(NoVoice::Terminal));
            tell_text_instead(host, &hello(), &settings, None);
            let told = test.host.calls().into_iter().filter(|call| {
                matches!(call, HostCall::Notify { body, .. }
                    if body == NoVoice::Terminal.message())
            });
            assert_eq!(told.count(), usize::from(!pill));
            test.core.shutdown();
        }
    }

    /// Copy audio puts a file with the text's first words on the clipboard
    /// and announces it as Copy does, twice in a row too, and with History
    /// off, where the last dictation still has its recording.
    #[test]
    fn a_recording_is_copied_as_a_file_and_announced() {
        let test = TestCore::new();
        let system = FakeSystem::new(&test.host);
        let host = test.host.as_ref();
        let state = test.core.backend();
        let saved = recorded(&test, "Can you check the login flow?", true);
        let buffered = recorded(&test, "Only the last one", false);
        assert!(state
            .db()
            .unwrap()
            .get_transcript_by_id(&buffered.id)
            .unwrap()
            .is_none());

        for id in [&saved.id, &saved.id, &buffered.id] {
            let result = copy_audio_in(state, host, &system, id).unwrap();
            assert_eq!(result.action, OutputAction::CopyAudio);
            assert_eq!(result.status, OutputStatus::Completed);
            assert_eq!(
                result.message,
                "Copied the audio as a file. Paste it into a folder or a chat."
            );
        }
        let copy = |name: &str| {
            [
                "scribe:output-started".to_string(),
                format!("SetClipboardFile({name:?})"),
                "scribe:output-completed".to_string(),
            ]
        };
        let login = copy("Can you check the login flow.wav");
        assert_eq!(
            trace(host, &system),
            [&login[..], &login[..], &copy("Only the last one.wav")[..]].concat()
        );
        // Two, each with the record of its name.
        assert_eq!(voice_files(&test), 4);
        assert_eq!(
            transcript_audio(&test.core, &buffered.id).unwrap(),
            b"RIFF Only the last one"
        );
        test.core.shutdown();
    }

    /// A recording that is gone gets the message Play gives, with nothing
    /// announced or left behind; so does an entry that is gone.
    #[test]
    fn a_recording_that_is_gone_is_not_copied() {
        let test = TestCore::new();
        let system = FakeSystem::new(&test.host);
        let host = test.host.as_ref();
        let state = test.core.backend();
        let entry = recorded(&test, "words", true);
        std::fs::remove_file(entry.audio_path.as_ref().unwrap()).unwrap();
        let without = Transcript::new_last_buffer("no clip", None, None, None).unwrap();
        state.db().unwrap().save_last_transcript(&without).unwrap();

        for id in [entry.id.as_str(), &without.id, "nobody"] {
            let error = copy_audio_in(state, host, &system, id).unwrap_err();
            assert_eq!(error.message, transcript_audio_missing().message);
            assert_eq!(
                transcript_audio(&test.core, id).unwrap_err().message,
                error.message
            );
        }
        assert!(trace(host, &system).is_empty());
        assert_eq!(voice_files(&test), 0);
        test.core.shutdown();
    }

    /// "Show file" hands the recording itself to the system, also that of a
    /// dictation that is not in History, and never a file that is gone.
    #[test]
    fn a_recording_is_shown_in_its_folder_unless_it_is_gone() {
        use crate::host::{Failing, HostCall};
        let test = TestCore::new();
        for history in [true, false] {
            let entry = recorded(&test, "words", history);
            let clip = PathBuf::from(entry.audio_path.unwrap());
            show_transcript_audio(&test.core, &entry.id).unwrap();
            assert_eq!(
                test.host.calls().last(),
                Some(&HostCall::ShowFile(clip.clone()))
            );

            let asked = test.host.calls().len();
            std::fs::remove_file(clip).unwrap();
            for id in [entry.id.as_str(), "nobody"] {
                let error = show_transcript_audio(&test.core, id).unwrap_err();
                assert_eq!(error.code, "transcript_audio_missing");
            }
            assert_eq!(test.host.calls().len(), asked);
        }

        let entry = recorded(&test, "words", true);
        test.host.fail(Failing::ShowFile);
        let error = show_transcript_audio(&test.core, &entry.id).unwrap_err();
        assert_eq!(error.code, "show_file_failed");
        assert!(error.message.ends_with(&Failing::ShowFile.message()));
        test.core.shutdown();
    }

    /// A clipboard another app holds fails as Copy does; a system that can't
    /// copy files says so before a file is made.
    #[test]
    fn a_recording_that_cannot_be_put_on_the_clipboard_says_so() {
        let test = TestCore::new();
        let host = test.host.as_ref();
        let state = test.core.backend();
        let entry = recorded(&test, "words", true);

        let unable = FakeSystem::new(&test.host).unable_to_paste("Not here.");
        let error = copy_audio_in(state, host, &unable, &entry.id).unwrap_err();
        assert_eq!(error.message, "Not here.");
        assert!(trace(host, &unable).is_empty());
        assert_eq!(voice_files(&test), 0);

        let busy = FakeSystem::new(&test.host).failing(Sys::SetClipboardFile(String::new()));
        copy_audio_in(state, host, &busy, &entry.id).unwrap_err();
        assert_eq!(
            trace(host, &busy),
            [
                "scribe:output-started",
                "SetClipboardFile(\"words.wav\")",
                "scribe:output-failed",
                "notify Scribe couldn't copy",
            ]
        );
        test.core.shutdown();
    }

    /// An entry deleted between the lookup and the copy leaves no voice file
    /// and is not handed out, even when its recording could not be deleted
    /// (something had it open), so that the copy still finds it. The Last
    /// Transcript Buffer still has the dictation in the first round, and in
    /// the second another one is in it.
    #[test]
    fn a_delete_during_a_copy_leaves_no_voice_file() {
        let test = TestCore::new();
        let state = test.core.backend();
        for replaced in [false, true] {
            let entry = recorded(&test, "words", true);
            if replaced {
                recorded(&test, "the next one", true);
            }
            let clip = entry.audio_path.clone().unwrap();
            let copied = voice_file_of(state, &entry.id, || {
                crate::data_hygiene::delete_transcript(&test.core, &entry.id).unwrap();
                std::fs::write(&clip, b"RIFF still open").unwrap();
            });
            assert_eq!(copied.unwrap_err().code, "transcript_audio_missing");
            assert_eq!(voice_files(&test), 0, "replaced: {replaced}");
        }
        test.core.shutdown();
    }
}
