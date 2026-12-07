# When the microphone is off

Scribe tells the user when it cannot hear the microphone, instead of recording silence.
Each reason is a variant of `MicOff` in `crates/scribe-core/src/mic_check.rs`.
The error code, the message and the notification title are defined there, in `MicOff::code`, `MicOff::message` and `MicOff::notification_title`.
`announce` in the same file plays the error cue, shows the notification, emits `scribe:microphone-off` and writes the log line `Microphone off (<code>): <message>`.
The frontend lists the same codes in `MICROPHONE_OFF_CODES` in `app/src/backend.ts`, so it shows nothing more for them.
The Windows end-to-end job (`app/e2e/windows/run.py`) looks for the log line and the notification titles.

The unit test `every_reason_has_a_code_a_message_a_title_and_a_docs_entry` fails when a reason is missing from this table.

| Variant | Code | Notification title | Message | Found |
| --- | --- | --- | --- | --- |
| `Muted` | `microphone_muted` | Scribe didn't record | Your microphone is muted in Windows. | At the key press |
| `AccessOff` | `microphone_access_off` | Scribe didn't record | Microphone access is turned off for this device in Windows privacy settings. | At the key press |
| `DesktopAppsBlocked` | `microphone_blocked` | Scribe didn't record | Windows is blocking microphone access for desktop apps. | At the key press |
| `Missing` | `no_microphone_selected` | Scribe didn't record | No microphone is available. Connect or enable a microphone, then try again. | At the key press |
| `Silent` | `microphone_silent` | Scribe heard nothing | Your microphone is sending no sound. Check its mute switch. | When a recording ends |
