# When the microphone is off

Scribe tells the user when it cannot hear the microphone, instead of recording silence without a word.
Each reason is a variant of `MicOff` in `crates/scribe-core/src/mic_check.rs`.
The error code, the message and the notification title are defined there, in `MicOff::code`, `MicOff::message` and `MicOff::notification_title`.
`announce` in the same file plays the error cue, shows the notification, emits `scribe:microphone-off` and writes the log line `Microphone off (<code>): <message>`.
The notification for one reason is shown once in 10 seconds (`NOTIFY_AGAIN_AFTER`), so pressing the key again does not stack notifications; the error cue plays for every press.
Both apps list the same codes in `MICROPHONE_OFF_CODES` (`native/src/pages/microphone/model.rs`, `app/src/backend.ts`), so they show nothing more for them.
Every reason but `WentSilent` means that nothing is being recorded; after `WentSilent` the recording goes on, so neither app holds back the notices that follow (`native/src/toasts/model.rs`, `app/src/App.tsx`).
The Windows end-to-end job (`app/e2e/windows/run.py`) looks for the log line and the notification titles.

The unit test `every_reason_has_a_code_a_message_a_title_and_a_docs_entry` fails when a reason is missing from this table.

| Variant | Code | Notification title | Message | Found |
| --- | --- | --- | --- | --- |
| `Muted` | `microphone_muted` | Scribe didn't record | Your microphone is muted in Windows. | At the key press |
| `AccessOff` | `microphone_access_off` | Scribe didn't record | Microphone access is turned off for this device in Windows privacy settings. | At the key press |
| `DesktopAppsBlocked` | `microphone_blocked` | Scribe didn't record | Windows is blocking microphone access for desktop apps. | At the key press |
| `Missing` | `no_microphone_selected` | Scribe didn't record | No microphone is available. Connect or enable a microphone, then try again. | At the key press |
| `Silent` | `microphone_silent` | Scribe can't hear your microphone | Your microphone is sending no sound. Check its mute switch. | In the first 0.3 s for a learned microphone (Windows); otherwise when a recording ends |
| `Silent` (macOS) | `microphone_silent` | Scribe can't hear your microphone | Your microphone is sending no sound. Check that Scribe is allowed to use it in System Settings > Privacy & Security > Microphone. | When a recording ends (macOS sends silence when the app has no microphone permission) |
| `WentSilent` | `microphone_went_silent` | Scribe can't hear your microphone | Your microphone went silent. Check its mute switch. Scribe is still recording. | While recording, once: a learned microphone (Windows) sent sound and then 10 s of zeros. The recording goes on |
| `Lost` | `microphone_lost` | Scribe lost your microphone | Your microphone stopped sending audio. What you said before that is saved in History. | While recording: the stream reported an error, sent nothing for 3 s after its first audio, or nothing at all for 10 s |

## A mute switch Windows can't see

Many USB and headset mute switches make the microphone send exact zeros, and Windows still reports it as unmuted.
Most working microphones never send exact zeros once they are running: even a quiet room has a noise floor far above `DIGITAL_SILENCE_PEAK`.
Some devices do send zeros in normal use, though: noise gates (NVIDIA Broadcast, Krisp, Voicemeeter, or one in the microphone or its driver) in every pause, Bluetooth headsets while they switch profiles, and slow drivers at the start.
In the middle of a recording a pause and a mute switch look the same, so zeros there never end it: they are silence like any other.
Zeros from the first moment are told apart by learning each microphone (`MicMemory`, kept in `microphones.json` in the app data folder):

- A microphone whose first sound came within 0.1 s, with no 0.1 s gap of zeros between sounds, three recordings running, is watched.
- A noise gate and a mute switch both send zeros between sounds, but not the same way: a gate makes short gaps (0.1 to 10 s, `SHORT_GAP`) in every pause, recording after recording; a mute switch makes one gap, or a late first sound.
  A recording with two or more short gaps is gate-like, and two gate-like recordings mark the microphone as sending zeros: it is then not watched until 8 clean recordings running.
- For a marked microphone, any recording with zeros after its first sound (one pause is enough) starts the 8 over, so one that sends zeros in pauses is not watched again after a few short dictations without a pause.
- A mute flipped off and on within one dictation, a press while muted and then unmuting, and a Bluetooth headset's slow start teach nothing either way, so they never switch the check off.
- Only a key that names one physical device is learned: the Windows endpoint id.
  On macOS and Linux the device keys are names or routing aliases (`alsa:default`, `alsa:pipewire`, `alsa:pulse`, and the `cpal:<index>:<name>` fallback) that may lead to a different device next time, so there is no learning and no live check there; they keep the check at the end of the recording (see `docs/PARITY.md`).

For a watched microphone the start cue waits for its first sound (a working one sends it in the first buffer, so the wait cannot be heard).
If 0.3 s of audio passes with nothing but zeros, the recording ends there: no start cue, no stop cue, only the error cue and the notification, and nothing is transcribed.
If it sent sound and then nothing but zeros for 10 s (`SILENT_STRETCH`), its mute switch may have been flipped mid-sentence: the error cue plays and the notification shows, once per recording, and Scribe goes on recording.
When the sound comes back, everything said after it is in the text.
The recording ends as every recording does: by the key, or by the silence limit the user set (60 s by default, not for hold-to-talk).
A limit of 10 s or less ends it first, with no warning.

Every other microphone keeps only the check at the end of the recording: a dictation that was zeros from start to stop is not transcribed, and the error cue and the notification follow the stop cue.

## A microphone that goes away

The capture stream reports an error when the microphone is unplugged or disabled.
Scribe also ends a recording whose stream stops sending audio for 3 s after its first buffer, or that sends nothing at all for 10 s (a Bluetooth headset switching to its hands-free profile can take seconds before its first buffer).
Either way the recording ends at once with the error cue (no stop cue) and the notification.
What was captured before is transcribed and saved to History, and not pasted: the user may have moved on, and a cut-off sentence is not what they meant to type.
Only a recording that was exact zeros up to the loss is dropped, since nothing was said.
