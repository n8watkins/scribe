# When the microphone is off

Scribe tells the user when it cannot hear the microphone, instead of recording silence.
Each reason is a variant of `MicOff` in `crates/scribe-core/src/mic_check.rs`.
The error code, the message and the notification title are defined there, in `MicOff::code`, `MicOff::message` and `MicOff::notification_title`.
`announce` in the same file plays the error cue, shows the notification, emits `scribe:microphone-off` and writes the log line `Microphone off (<code>): <message>`.
The notification for one reason is shown once in 10 seconds (`NOTIFY_AGAIN_AFTER`), so pressing the key again does not stack notifications; the error cue plays for every press.
The frontend lists the same codes in `MICROPHONE_OFF_CODES` in `app/src/backend.ts`, so it shows nothing more for them.
The Windows end-to-end job (`app/e2e/windows/run.py`) looks for the log line and the notification titles.

The unit test `every_reason_has_a_code_a_message_a_title_and_a_docs_entry` fails when a reason is missing from this table.

| Variant | Code | Notification title | Message | Found |
| --- | --- | --- | --- | --- |
| `Muted` | `microphone_muted` | Scribe didn't record | Your microphone is muted in Windows. | At the key press |
| `AccessOff` | `microphone_access_off` | Scribe didn't record | Microphone access is turned off for this device in Windows privacy settings. | At the key press |
| `DesktopAppsBlocked` | `microphone_blocked` | Scribe didn't record | Windows is blocking microphone access for desktop apps. | At the key press |
| `Missing` | `no_microphone_selected` | Scribe didn't record | No microphone is available. Connect or enable a microphone, then try again. | At the key press |
| `Silent` | `microphone_silent` | Scribe can't hear your microphone | Your microphone is sending no sound. Check its mute switch. | In the first 0.3 s, or after 1.5 s of zeros mid-recording, for a learned microphone; otherwise when a recording ends |
| `Lost` | `microphone_lost` | Scribe lost your microphone | Your microphone stopped sending audio. What you said before that is saved in History. | While recording: the stream reported an error, or sent nothing for 3 s |

## A mute switch Windows can't see

Many USB and headset mute switches make the microphone send exact zeros, and Windows still reports it as unmuted.
A working microphone never sends exact zeros once it is running: even a quiet room has a noise floor far above `DIGITAL_SILENCE_PEAK`.
Some devices do send zeros in normal use, though: noise gates (NVIDIA Broadcast, Krisp, Voicemeeter), Bluetooth headsets while they switch profiles, and slow drivers at the start.
So Scribe learns each microphone (`MicMemory`, kept in `microphones.json` in the app data folder):

- A microphone whose first sound came within 0.1 s, with no 0.1 s gap of zeros between sounds, three recordings running, is watched.
- A microphone that once sends zeros in a recording that also had sound is not watched until it has 20 such clean recordings running, so a noise gate is never cut off.

For a watched microphone the start cue waits for its first sound (a working one sends it in the first buffer, so the wait cannot be heard).
If 0.3 s of audio passes with nothing but zeros, the recording ends there: no start cue, no stop cue, only the error cue and the notification, and nothing is transcribed.
If it goes to zeros for 1.5 s after it sent sound, the recording ends the same way and what was said before is transcribed and saved to History, not pasted.

Every other microphone keeps the check at the end of the recording: a dictation that was zeros from start to stop is not transcribed, and the error cue and the notification follow the stop cue.

## A microphone that goes away

The capture stream reports an error when the microphone is unplugged or disabled, and Scribe also ends a recording whose stream sends nothing for 3 s.
Either way the recording ends at once with the error cue (no stop cue) and the notification.
What was captured before is transcribed and saved to History when it holds speech, and not pasted: the user may have moved on, and a cut-off sentence is not what they meant to type.
With no speech before the loss nothing is saved.
