//! Selected-text transform: the user highlights text in any app, gives Scribe
//! an instruction ("make this concise", "translate to Spanish", "fix grammar"),
//! and Scribe replaces the selection in place with the local-LLM-transformed
//! text. This turns Scribe into an inline AI editor.
//!
//! The flow has three pieces, kept deliberately separable so the LLM assembly
//! is unit-testable without any OS input:
//!   1. `capture_selection`: copy the current selection out of the focused app
//!      (Ctrl+C, or Ctrl+Shift+C in a console) and put what was on the
//!      clipboard straight back, so the clipboard is the user's own while they
//!      speak and the model works. The clipboard sequence number tells a real
//!      copy apart from "nothing was selected".
//!   2. `transform`: send (selection, instruction) to the local LLM via the
//!      reused `note_analysis::analyze_text` client and return the rewritten
//!      text.
//!   3. `apply_result`: paste the rewritten text back over the still-selected
//!      original (Ctrl+V, via the proven `output` paste path, which borrows the
//!      clipboard and gives it back).
//!
//! Selection capture/apply go through the `platform` layer (the clipboard and
//! synthetic keystrokes), which reports them as unsupported on systems that
//! can't do them yet. The LLM assembly (`build_messages`) and the round-trip
//! (`transform`) are platform-independent.

use std::time::Duration;

use crate::core::Core;
use crate::error::CommandError;
use crate::events::CoreEvent;
use crate::host::Host;
use crate::output::OutputResult;
use crate::platform::{self, PasteTarget, WindowId};
use crate::settings::AppSettings;

/// A transform is an interactive edit, so a stalled local server must not hold
/// the user's selection hostage for minutes. Notes analysis keeps its longer
/// budget in `note_analysis`.
pub const TRANSFORM_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the target app gets to publish the copied selection, and how often
/// the clipboard sequence number is checked while waiting.
const COPY_TIMEOUT: Duration = Duration::from_millis(500);
const COPY_POLL: Duration = Duration::from_millis(15);
/// Some apps publish the copy in several steps (text first, then rich
/// formats); a short settle after the first change lets them finish.
const COPY_SETTLE: Duration = Duration::from_millis(30);

/// Transform Selection rides on the Local AI connection; with that switched
/// off, no selection may be copied or sent anywhere.
pub fn ensure_enabled(settings: &AppSettings) -> Result<(), CommandError> {
    if settings.notes_analysis_enabled {
        Ok(())
    } else {
        Err(CommandError::new(
            "local_ai_off",
            "Turn on Local AI in Settings to use Transform selection.",
        ))
    }
}

/// Waits for the clipboard sequence number to move past `before`, checking
/// every `poll` for at most `timeout`. Returns false when it never changed,
/// which means the copy put nothing on the clipboard (nothing was selected).
/// `read` and `sleep` are injected so the logic is testable without a desktop.
pub fn wait_for_sequence_change(
    mut read: impl FnMut() -> u32,
    before: u32,
    timeout: Duration,
    poll: Duration,
    mut sleep: impl FnMut(Duration),
) -> bool {
    let attempts = (timeout.as_millis() / poll.as_millis().max(1)).max(1);
    for _ in 0..attempts {
        sleep(poll);
        if read() != before {
            return true;
        }
    }
    false
}

/// Whether the transformed text may be pasted into the current foreground
/// window. The window the selection came from is fine; so is one of Scribe's
/// own windows (the user clicked the pill to stop), because the paste focus
/// guard then returns focus to the app underneath. Any other app means the
/// user moved on, and pasting there would drop text into the wrong place.
pub fn may_paste_into(foreground: WindowId, source: WindowId, foreground_is_own: bool) -> bool {
    foreground == source || foreground_is_own
}

/// System prompt that pins the model to a pure text editor: output the
/// transformed text and nothing else. Kept terse on purpose: small local
/// models follow short, blunt instructions best.
const SYSTEM_PROMPT: &str = "You are a precise text editor. Apply the user's instruction to the text below. Output ONLY the transformed text, with no preamble, no explanations, no quotes.";

/// Assembles the (system, user) chat messages for a transform. Pure and
/// unit-tested: the instruction and the selection are laid out so the model
/// can't confuse the two (explicit `Instruction:` / `Text:` labels with a
/// separator), which matters most for tiny local models.
pub fn build_messages(selection: &str, instruction: &str) -> (String, String) {
    let system = SYSTEM_PROMPT.to_string();
    let user = format!(
        "Instruction: {instruction}\n\n---\nText:\n{selection}",
        instruction = instruction.trim(),
        selection = selection
    );
    (system, user)
}

/// Runs one transform against the local LLM and returns the trimmed result.
///
/// Reuses `note_analysis::analyze_text` (the same OpenAI-compatible client the
/// Notes feature uses) so there is a single LLM code path and no new
/// endpoint/model settings: the caller passes the existing
/// `notes_analysis_endpoint` / `notes_analysis_model`.
///
/// Errors when the selection or instruction is empty (nothing to do), or when
/// the LLM call itself fails.
pub fn transform(
    selection: &str,
    instruction: &str,
    endpoint: &str,
    model: &str,
) -> Result<String, CommandError> {
    if selection.trim().is_empty() {
        return Err(CommandError::new(
            "selection_empty",
            "No text was selected. Highlight some text first, then transform it.",
        ));
    }
    if instruction.trim().is_empty() {
        return Err(CommandError::new(
            "instruction_empty",
            "No instruction was given. Say or type what to do with the selected text.",
        ));
    }

    let (system, user) = build_messages(selection, instruction);
    let outcome = crate::note_analysis::analyze_text_with_timeout(
        endpoint,
        model,
        &system,
        &user,
        TRANSFORM_TIMEOUT,
    )?;
    Ok(outcome.analysis.trim().to_string())
}

/// Tells the user a transform failed: `scribe:selection-transform-failed` for
/// Scribe's own window, then the system notification, because they are in
/// another app and that window is usually closed.
pub(crate) fn announce_failed(host: &dyn Host, message: &str) {
    host.emit(CoreEvent::SelectionTransformFailed(message.to_string()));
    crate::output::notify(host, "Scribe couldn't transform the text", message);
}

/// The original selection and where it came from. It holds nothing of the
/// clipboard: `capture_selection` has already put the user's own back, so a
/// transform can be abandoned anywhere without a trace, and what the user
/// copies while it runs is never overwritten.
pub struct CapturedSelection {
    pub selection: String,
    /// The foreground window the selection was copied from.
    source_window: WindowId,
    /// The same, as the paste's target.
    source: Option<PasteTarget>,
}

#[cfg(test)]
impl CapturedSelection {
    pub(crate) fn of(selection: &str) -> Self {
        Self {
            selection: selection.into(),
            source_window: 0,
            source: None,
        }
    }
}

/// Copies the current selection out of the focused app and puts the user's
/// clipboard back. Returns None when nothing was selected: the copy left the
/// clipboard sequence number unchanged, so the clipboard was never touched and
/// there is nothing to restore.
///
/// Sequence: snapshot the clipboard -> synthesize the copy shortcut (Ctrl+C,
/// or Ctrl+Shift+C in a console) -> wait for the clipboard sequence number to
/// change -> read the clipboard back as the selection -> restore the snapshot.
/// Fails before copying when what is on the clipboard could not be put back.
pub fn capture_selection() -> Result<Option<CapturedSelection>, CommandError> {
    use std::thread;

    let source_window = platform::foreground_window();
    let source = platform::foreground_target();
    let console = platform::is_console_window(source_window);

    let prev_clipboard = platform::try_save_clipboard_snapshot().map_err(|error| {
        log::warn!(
            "Transform selection can't borrow the clipboard: {}",
            error.message
        );
        CommandError::new(
            error.code,
            "Scribe couldn't use the clipboard, because it couldn't have put back what you copied.",
        )
    })?;
    let before = platform::clipboard_sequence_number();

    platform::send_copy_shortcut(console)?;

    let copied = wait_for_sequence_change(
        platform::clipboard_sequence_number,
        before,
        COPY_TIMEOUT,
        COPY_POLL,
        thread::sleep,
    );
    if !copied {
        log::info!("Transform selection: the copy changed nothing, so no text is selected.");
        return Ok(None);
    }
    thread::sleep(COPY_SETTLE);

    let selection = read_clipboard_text().unwrap_or_default();
    // Read after the text: asking for it can itself count as a change, when
    // the app only promised it.
    let copied = platform::clipboard_sequence_number();
    if let Err(error) = platform::restore_clipboard_if_unchanged(&prev_clipboard, copied) {
        log::warn!(
            "Could not restore the clipboard after copying the selection: {}",
            error.message
        );
    }

    Ok(Some(CapturedSelection {
        selection,
        source_window,
        source,
    }))
}

/// Brings back the app the user was in before Scribe's own window took focus,
/// so the typed Dashboard panel copies from that app instead of from Scribe.
pub fn focus_previous_app() -> Result<(), CommandError> {
    platform::ensure_foreign_focus()
}

/// Pastes `text` over the still-selected original.
///
/// When the user has moved to another app while the model was working, the
/// text is left on the clipboard instead (the error says so), because pasting
/// into whatever is in front now would drop it in the wrong place.
pub fn apply_result(
    core: &Core,
    text: &str,
    captured: CapturedSelection,
) -> Result<OutputResult, CommandError> {
    apply_transformed(core, text, captured)
}

/// [`apply_result`] without the app, for this lane's own callers.
fn apply_transformed(
    core: &Core,
    text: &str,
    captured: CapturedSelection,
) -> Result<OutputResult, CommandError> {
    let foreground = platform::foreground_window();
    if !may_paste_into(
        foreground,
        captured.source_window,
        platform::is_own_window(foreground),
    ) {
        // Private like every clipboard write Scribe makes on the user's
        // behalf: kept out of Clipboard History and the cloud clipboard.
        crate::output::set_private_clipboard_text(text)?;
        return Err(CommandError::new(
            "transform_target_changed",
            format!(
                "You switched windows while Scribe was rewriting. The result is on your clipboard: press {} to paste it.",
                platform::PASTE_SHORTCUT
            ),
        ));
    }

    // Paste the transformed text over the highlighted selection (capture only
    // sent a copy, so the selection is still active). `paste_text` handles the
    // focus guard and modifier release, pastes only into the window the
    // selection came from, and gives the clipboard back.
    let result = crate::output::paste_text(core, text, captured.source)?;
    if result.status == crate::output::OutputStatus::PasteSkipped {
        // Windows would have blocked the paste (an administrator window), or
        // the app didn't take it: the result was left on the clipboard. Say so.
        return Err(CommandError::new("transform_paste_blocked", result.message));
    }

    Ok(result)
}

/// Reads the current clipboard as text (arboard). Returns None when the
/// clipboard holds no text or could not be read.
fn read_clipboard_text() -> Option<String> {
    let mut clipboard = platform::open_clipboard().ok()?;
    clipboard.get_text().ok()
}

/// The typed Transform Selection (the `transform_selection` command): hands
/// focus back to the app the user was in, copies its selection, rewrites it
/// with the local LLM and pastes the result over it. Blocks.
pub fn transform_selection_blocking(
    core: &Core,
    instruction: &str,
) -> Result<OutputResult, CommandError> {
    use crate::selection_transform;

    if instruction.trim().is_empty() {
        return Err(CommandError::new(
            "instruction_empty",
            "No instruction was given. Type what to do with the selected text.",
        ));
    }

    let (endpoint, model) = {
        let state = core.backend();
        let settings = state.db()?.get_settings()?;
        selection_transform::ensure_enabled(&settings)?;
        (
            settings.notes_analysis_endpoint,
            settings.notes_analysis_model,
        )
    };

    // 1. The button click left Scribe in front: hand focus back to the app the
    //    user was in, so the copy reads their selection and not Scribe's.
    selection_transform::focus_previous_app()?;

    // 2. Copy the current selection out of that app.
    let captured = selection_transform::capture_selection()?
        .filter(|captured| !captured.selection.trim().is_empty())
        .ok_or_else(|| {
            CommandError::new(
                "selection_empty",
                "No text was selected. Highlight some text in the other app first, then transform it.",
            )
        })?;

    // 3. Rewrite it with the local LLM.
    let transformed =
        selection_transform::transform(&captured.selection, instruction, &endpoint, &model)?;

    // 4. Paste the result back over the still-selected original.
    apply_transformed(core, &transformed, captured)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn build_messages_labels_instruction_and_text() {
        let (system, user) = build_messages("Hello world", "make it uppercase");

        // The system prompt pins the model to "output only the transformed text".
        assert!(system.contains("precise text editor"));
        assert!(system.contains("ONLY the transformed text"));

        // The user message keeps the instruction and the text clearly separated.
        assert_eq!(
            user,
            "Instruction: make it uppercase\n\n---\nText:\nHello world"
        );
    }

    #[test]
    fn build_messages_trims_the_instruction_but_preserves_the_selection() {
        // Leading/trailing whitespace on a spoken/typed instruction is noise;
        // the selection is preserved verbatim (its own whitespace can matter).
        let (_system, user) = build_messages("  keep my spaces  ", "  fix grammar  ");

        assert!(user.starts_with("Instruction: fix grammar\n\n"));
        assert!(user.ends_with("Text:\n  keep my spaces  "));
    }

    #[test]
    fn ensure_enabled_requires_local_ai() {
        let mut settings = AppSettings {
            notes_analysis_enabled: false,
            ..Default::default()
        };
        let error = ensure_enabled(&settings).unwrap_err();
        assert_eq!(error.code, "local_ai_off");
        assert!(error.message.contains("Turn on Local AI"));

        settings.notes_analysis_enabled = true;
        assert!(ensure_enabled(&settings).is_ok());
    }

    #[test]
    fn sequence_change_is_detected_on_a_later_poll() {
        let mut reads = vec![7, 7, 8].into_iter();
        let mut slept = Vec::new();
        let changed = wait_for_sequence_change(
            || reads.next().unwrap_or(8),
            7,
            Duration::from_millis(500),
            Duration::from_millis(15),
            |delay| slept.push(delay),
        );
        assert!(changed);
        assert_eq!(slept.len(), 3);
    }

    #[test]
    fn unchanged_sequence_means_nothing_was_selected() {
        let mut polls = 0;
        let changed = wait_for_sequence_change(
            || 42,
            42,
            Duration::from_millis(500),
            Duration::from_millis(15),
            |_| polls += 1,
        );
        assert!(!changed);
        // 500 ms at 15 ms per poll: the wait is bounded, not endless.
        assert_eq!(polls, 33);
    }

    #[test]
    fn sequence_wait_polls_at_least_once_for_tiny_timeouts() {
        let mut polls = 0;
        let changed = wait_for_sequence_change(
            || 2,
            1,
            Duration::from_millis(1),
            Duration::from_millis(15),
            |_| polls += 1,
        );
        assert!(changed);
        assert_eq!(polls, 1);
    }

    #[test]
    fn paste_goes_to_the_source_window_or_through_scribe() {
        // The window the selection came from.
        assert!(may_paste_into(100, 100, false));
        // One of Scribe's own windows (the pill was clicked to stop).
        assert!(may_paste_into(200, 100, true));
        // The user moved to another app: keep the result on the clipboard.
        assert!(!may_paste_into(300, 100, false));
    }

    #[test]
    fn transform_rejects_empty_selection() {
        let error = transform("   ", "fix grammar", "http://127.0.0.1:1/v1", "m").unwrap_err();
        assert_eq!(error.code, "selection_empty");
    }

    #[test]
    fn transform_rejects_empty_instruction() {
        let error = transform("some text", "  ", "http://127.0.0.1:1/v1", "m").unwrap_err();
        assert_eq!(error.code, "instruction_empty");
    }

    /// One-shot OpenAI-compatible mock, mirroring the helper in
    /// `note_analysis::tests`: answers each connection in order and captures the
    /// request line + body so the assembled prompt can be asserted.
    fn mock_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());

        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0_u8; 65536];
                let mut request = Vec::new();
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some(headers_end) = text.find("\r\n\r\n") {
                        let content_length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if request.len() >= headers_end + 4 + content_length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let payload = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                );
                stream.write_all(payload.as_bytes()).unwrap();
            }
            requests
        });

        (endpoint, handle)
    }

    fn completion_response(content: &str) -> String {
        serde_json::json!({
            "model": "test-model",
            "choices": [{ "message": { "role": "assistant", "content": content } }],
        })
        .to_string()
    }

    #[test]
    fn transform_round_trips_selection_and_instruction_and_trims() {
        let (endpoint, handle) = mock_server(vec![completion_response("  HELLO WORLD  \n")]);

        let result = transform(
            "hello world",
            "make it uppercase",
            &format!("{}/", endpoint), // trailing slash must be tolerated
            "my-model",
        )
        .unwrap();

        // The result is trimmed of the model's surrounding whitespace.
        assert_eq!(result, "HELLO WORLD");

        // The request carried the system prompt, the instruction, and the
        // selection text in the assembled message.
        let requests = handle.join().unwrap();
        assert!(requests[0].starts_with("POST /v1/chat/completions"));
        assert!(requests[0].contains("precise text editor"));
        assert!(requests[0].contains("make it uppercase"));
        assert!(requests[0].contains("hello world"));
    }

    #[test]
    fn transform_surfaces_llm_errors() {
        // Nobody answers: the underlying analyze_text error (mentioning the
        // endpoint) propagates out.
        let server = crate::note_analysis::test_unreachable::Unreachable::new();
        let endpoint = server.endpoint();
        let error = transform("text", "instruction", &endpoint, "m").unwrap_err();
        assert!(error.to_string().contains(&endpoint), "{error}");
    }
}
