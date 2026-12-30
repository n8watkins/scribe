//! The notices' rules, as today's App.tsx has them: every engine event's
//! words and tone, which ones the "Notifications" setting turns off, the
//! quiet spell, the stack of two, and how long each stays.

use std::time::Duration;

use scribe_core::{error::CommandError, events::CoreEvent, mic_check::MicOff, models::ModelStatus};

use super::fixtures as f;
use super::model::*;

fn notice(tone: Tone, message: &str) -> Option<Notice> {
    Some(Notice::new(tone, message))
}

/// What `event` shows with "Notifications" `on`.
fn shown(on: bool, event: CoreEvent) -> Option<Notice> {
    let mut gates = Gates::new();
    gates.set_settings(on, true);
    gates
        .take(Heard::of(&event).expect("a notice event"))
        .notice
}

#[test]
fn every_event_has_todays_words_and_tone() {
    let cases: Vec<(CoreEvent, Option<Notice>)> = vec![
        (
            f::recording_started("USB Mic", false),
            notice(Tone::Info, "Recording with USB Mic."),
        ),
        (
            f::recording_started("Laptop Mic", true),
            notice(
                Tone::Info,
                "Your chosen microphone isn't connected, so Scribe is using Laptop Mic.",
            ),
        ),
        (
            f::recording_stopped("too_short", None),
            notice(
                Tone::Error,
                "Recording was too short. Hold the hotkey longer and try again.",
            ),
        ),
        (
            f::recording_stopped("too_short", Some("Hold it a bit longer.")),
            notice(Tone::Error, "Hold it a bit longer."),
        ),
        (
            f::recording_error("recording_failed", "The recording failed."),
            notice(Tone::Error, "The recording failed."),
        ),
        (
            f::transcribed("hello"),
            notice(Tone::Success, "Transcript ready."),
        ),
        (
            f::model_progress(ModelStatus::Downloaded),
            notice(Tone::Success, "Model downloaded."),
        ),
        (
            f::model_progress(ModelStatus::Selected),
            notice(Tone::Success, "Model downloaded."),
        ),
        (
            f::output("completed", "Pasted into the active app."),
            notice(Tone::Success, "Pasted into the active app."),
        ),
        (
            f::output(
                "paste_skipped",
                "Copied. Paste skipped: Scribe was in front.",
            ),
            notice(Tone::Info, "Copied. Paste skipped: Scribe was in front."),
        ),
        (
            f::save_failed("The dictation could not be saved to History."),
            notice(Tone::Error, "The dictation could not be saved to History."),
        ),
        (
            f::nothing_heard("Nothing heard.", false),
            notice(Tone::Info, "Nothing heard."),
        ),
        (
            f::nothing_heard("Nothing heard. The recording was kept.", true),
            Some(Notice {
                message: "Nothing heard. The recording was kept.".into(),
                tone: Tone::Info,
                action: Some(Action::TranscribeAnyway),
            }),
        ),
        (
            f::microphone_off(MicOff::Muted, "Your microphone is muted in Windows."),
            notice(Tone::Error, "Your microphone is muted in Windows."),
        ),
        (
            f::output_failed("Paste failed."),
            notice(Tone::Error, "Paste failed."),
        ),
        (
            CoreEvent::SelectionTransformed("Rewritten.".into()),
            notice(Tone::Success, "Selection transformed."),
        ),
        (
            CoreEvent::SelectionTransformFailed("Highlight some text first.".into()),
            notice(Tone::Error, "Highlight some text first."),
        ),
        (
            CoreEvent::SelectionTransformFailed(String::new()),
            notice(Tone::Error, "Couldn't transform the selection."),
        ),
        (
            f::hotkeys_failed(&[
                ("Ctrl+Backquote", "Taken."),
                ("Ctrl+Shift+Space", "In use."),
            ]),
            notice(
                Tone::Error,
                "Hotkey(s) failed to register: Ctrl + ~ (tilde): Taken.; Ctrl + Shift + Space: In use.",
            ),
        ),
        (
            f::update("0.17.0", true, true),
            notice(
                Tone::Info,
                "Scribe 0.17.0 is available. Open General to install it.",
            ),
        ),
        (
            f::update("0.17.0", true, false),
            notice(
                Tone::Info,
                "Scribe 0.17.0 is available. Open General to download it.",
            ),
        ),
    ];
    for (event, expected) in cases {
        let name = event.name();
        assert_eq!(shown(true, event), expected, "{name}");
    }
}

#[test]
fn the_setting_turns_off_only_what_it_turns_off_today() {
    // Off: the routine notices.
    for event in [
        f::recording_started("USB Mic", false),
        f::recording_stopped("too_short", None),
        f::recording_error("recording_failed", "Failed."),
        f::transcribed("hello"),
        f::model_progress(ModelStatus::Downloaded),
        f::output("completed", "Pasted."),
        f::nothing_heard("Nothing heard.", false),
        f::output_failed("Paste failed."),
    ] {
        let name = event.name();
        assert_eq!(
            shown(false, event),
            None,
            "{name} shows with the setting off"
        );
    }
    // Always: what the user must hear.
    for event in [
        f::recording_started("Laptop Mic", true),
        f::output("paste_skipped", "Paste skipped."),
        // A press that recorded nothing for want of a model.
        f::recording_error("speech_model_needed", "Scribe needs a speech model."),
        f::recording_error("speech_model_downloading", "Still downloading."),
        f::recording_error("whisper_model_missing", "It is missing."),
        f::save_failed("Not saved."),
        f::nothing_heard("Nothing heard.", true),
        f::microphone_off(MicOff::Missing, "No microphone."),
        CoreEvent::SelectionTransformed("x".into()),
        CoreEvent::SelectionTransformFailed("No.".into()),
        f::hotkeys_failed(&[("Ctrl+Space", "Taken.")]),
        f::update("0.17.0", true, true),
    ] {
        let name = event.name();
        assert!(
            shown(false, event).is_some(),
            "{name} is silent with the setting off"
        );
    }
}

#[test]
fn events_that_show_nothing() {
    for event in [
        f::recording_stopped("completed", None),
        f::recording_stopped("cancelled", None),
        f::model_progress(ModelStatus::Downloading),
        f::update("0.17.0", false, true),
        CoreEvent::HotkeyAction("toggle_dictation".into()),
    ] {
        let name = event.name();
        assert!(
            Heard::of(&event).is_none_or(|heard| {
                let mut gates = Gates::new();
                gates.set_settings(true, true);
                gates.take(heard).notice.is_none()
            }),
            "{name}"
        );
    }
}

#[test]
fn notifications_are_off_until_the_settings_are_read() {
    let mut gates = Gates::new();
    assert_eq!(
        gates.take(Heard::of(&f::transcribed("hi")).unwrap()).notice,
        None
    );
    gates.take(Heard::of(&f::settings(true, false)).unwrap());
    assert!(gates.notifications && !gates.history);
    assert!(
        gates
            .take(Heard::of(&f::transcribed("hi")).unwrap())
            .notice
            .is_some()
    );
}

#[test]
fn a_lost_microphone_quiets_the_routine_notices_until_the_next_recording() {
    for starter in [
        f::recording_error("microphone_unavailable", "The microphone went away."),
        f::microphone_off(MicOff::Lost, "The microphone went away."),
        f::microphone_off(MicOff::Silent, "The microphone sent only silence."),
    ] {
        let mut gates = Gates::new();
        gates.set_settings(true, true);
        let outcome = gates.take(Heard::of(&starter).unwrap());
        assert!(outcome.quiet && outcome.notice.is_some());
        for routine in [
            f::transcribed("hi"),
            f::output("completed", "Pasted."),
            f::nothing_heard("Nothing heard.", false),
        ] {
            assert_eq!(gates.take(Heard::of(&routine).unwrap()).notice, None);
        }
        // Not quieted: the kept recording's offer, a skipped paste.
        assert!(
            gates
                .take(Heard::of(&f::nothing_heard("Nothing heard.", true)).unwrap())
                .notice
                .is_some()
        );
        assert!(
            gates
                .take(Heard::of(&f::output("paste_skipped", "Skipped.")).unwrap())
                .notice
                .is_some()
        );
        // A fresh recording ends the spell.
        gates.take(Heard::of(&f::recording_started("Mic", false)).unwrap());
        assert!(
            gates
                .take(Heard::of(&f::transcribed("hi")).unwrap())
                .notice
                .is_some()
        );
    }
    // A muted microphone does not quiet anything.
    let mut gates = Gates::new();
    let outcome = gates.take(Heard::of(&f::microphone_off(MicOff::Muted, "Muted.")).unwrap());
    assert!(!outcome.quiet);
}

#[test]
fn a_microphone_that_went_silent_is_told_and_its_recording_goes_on_as_usual() {
    let mut gates = Gates::new();
    gates.set_settings(true, true);
    let told = f::microphone_off(MicOff::WentSilent, MicOff::WentSilent.message());
    let outcome = gates.take(Heard::of(&told).unwrap());
    assert!(!outcome.quiet);
    assert_eq!(
        outcome.notice,
        Some(Notice::new(
            Tone::Error,
            "Your microphone went silent. Check its mute switch. Scribe is still recording."
        ))
    );
    for routine in [f::transcribed("hi"), f::output("completed", "Pasted.")] {
        assert!(gates.take(Heard::of(&routine).unwrap()).notice.is_some());
    }
}

#[test]
fn the_microphone_fallback_is_told_once_per_unplugging() {
    let mut gates = Gates::new();
    let fallback = || Heard::of(&f::recording_started("Laptop Mic", true)).unwrap();
    assert!(gates.take(fallback()).notice.is_some());
    assert_eq!(gates.take(fallback()).notice, None);
    // The chosen microphone is back: the next fallback is told again.
    gates.take(Heard::of(&f::recording_started("USB Mic", false)).unwrap());
    assert!(gates.take(fallback()).notice.is_some());
}

#[test]
fn an_update_is_told_once_per_version() {
    let mut gates = Gates::new();
    let announced = |version: &str| Heard::of(&f::update(version, true, true)).unwrap();
    assert!(gates.take(announced("0.17.0")).notice.is_some());
    assert_eq!(gates.take(announced("0.17.0")).notice, None);
    assert!(gates.take(announced("0.18.0")).notice.is_some());
}

#[test]
fn notices_stay_five_seconds_errors_nine_and_a_button_until_used() {
    assert_eq!(
        Notice::new(Tone::Info, "a").lifetime(),
        Some(Duration::from_secs(5))
    );
    assert_eq!(
        Notice::new(Tone::Success, "a").lifetime(),
        Some(Duration::from_secs(5))
    );
    assert_eq!(
        Notice::new(Tone::Error, "a").lifetime(),
        Some(Duration::from_secs(9))
    );
    let offer = Notice {
        action: Some(Action::TranscribeAnyway),
        ..Notice::new(Tone::Info, "a")
    };
    assert_eq!(offer.lifetime(), None);
    let undo = Notice {
        action: Some(Action::Undo),
        ..Notice::new(Tone::Success, "a")
    };
    assert_eq!(undo.lifetime(), Some(Duration::from_secs(10)));
}

fn messages(stack: &Stack) -> Vec<&str> {
    stack
        .toasts()
        .iter()
        .map(|toast| toast.notice.message.as_str())
        .collect()
}

#[test]
fn the_stack_keeps_two_and_drops_the_oldest_plain_notice() {
    let mut stack = Stack::default();
    stack.push(Notice::new(Tone::Info, "one"));
    stack.push(Notice::new(Tone::Info, "two"));
    stack.push(Notice::new(Tone::Error, "three"));
    assert_eq!(messages(&stack), ["two", "three"]);

    // A notice with a button stays; the plain one after it goes first.
    let offer = |message: &str| Notice {
        action: Some(Action::TranscribeAnyway),
        ..Notice::new(Tone::Info, message)
    };
    let mut stack = Stack::default();
    stack.push(offer("kept"));
    stack.push(Notice::new(Tone::Info, "a"));
    stack.push(Notice::new(Tone::Info, "b"));
    assert_eq!(messages(&stack), ["kept", "b"]);
    // A newer offer replaces the older one.
    stack.push(offer("newer"));
    assert_eq!(messages(&stack), ["b", "newer"]);

    // Two deletes can both be undone, and neither replaces the offer.
    let undo = |message: &str| Notice {
        action: Some(Action::Undo),
        ..Notice::new(Tone::Success, message)
    };
    stack.push(undo("first"));
    assert_eq!(messages(&stack), ["newer", "first"]);
    let mut undos = Stack::default();
    undos.push(undo("first"));
    undos.push(Notice::new(Tone::Info, "plain"));
    undos.push(undo("second"));
    assert_eq!(messages(&undos), ["first", "second"]);

    // Dismissed by number, once.
    stack.push(Notice::new(Tone::Info, "plain"));
    assert_eq!(messages(&stack), ["newer", "first"]);
    let id = stack.toasts()[1].id;
    assert!(stack.dismiss(id));
    assert!(!stack.dismiss(id));
    assert_eq!(messages(&stack), ["newer"]);
}

#[test]
fn transcribe_anyway_says_where_the_text_went() {
    let text = |note| {
        Ok(Transcribed::Text {
            text: "quiet words".into(),
            note,
        })
    };
    assert_eq!(
        transcribed_notice(text(false), true),
        Notice::new(
            Tone::Success,
            "Saved to History: \u{201c}quiet words\u{201d}"
        )
    );
    assert_eq!(
        transcribed_notice(text(false), false),
        Notice::new(
            Tone::Success,
            "History is off, so it is not saved there. Paste last has it: \u{201c}quiet words\u{201d}"
        )
    );
    assert_eq!(
        transcribed_notice(text(true), false),
        Notice::new(Tone::Success, "Saved to Notes: \u{201c}quiet words\u{201d}")
    );
    assert_eq!(
        transcribed_notice(Ok(Transcribed::Nothing), true),
        Notice::new(Tone::Info, "Still nothing heard in that recording.")
    );
    assert_eq!(
        transcribed_notice(
            Err(CommandError::new(
                "nothing_heard_missing",
                "There is no recording to transcribe."
            )),
            true
        ),
        Notice::new(Tone::Error, "There is no recording to transcribe.")
    );
    assert_eq!(
        transcribed_notice(
            Err(CommandError::new("recording_failed", "io error 5")),
            true
        ),
        Notice::new(
            Tone::Error,
            "Recording failed. Check the selected microphone, then try again."
        )
    );
    assert_eq!(error_text(&CommandError::new("some_code", "")), "some_code");
}

#[test]
fn hotkeys_are_written_as_settings_shows_them() {
    assert_eq!(format_hotkey("Ctrl+Backquote"), "Ctrl + ~ (tilde)");
    assert_eq!(format_hotkey("Alt+Space"), "Alt + Space");
}
