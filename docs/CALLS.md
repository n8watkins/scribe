# Recording both sides of a PC call

How Scribe records a video call: what the other people say, and what you say, as two separate recordings with one clock.
This page is the design, and it says which part is built.
The plan it belongs to is in [`ROADMAP.md`](ROADMAP.md), under "PC calls and speaker labels" and "Calls".

**Built so far:** the sound, in `crates/scribe-ambient-audio`.
**Not built:** the question, the database, the pages and the tray.
Nothing in Scribe starts a call recording yet.

## What it does

- **Them** is what the call app plays.
- **Me** is the microphone.
- The two are never mixed: not while recording, not on disk, not for the speech engine.
- Nothing joins the call, and nothing is sent anywhere.
- It is sound only, no picture.
- It asks every time, because everyone on the call has to agree.
  Before the yes nothing is opened and nothing is saved.

## How the sound is captured

### Me

The same microphone input always-on listening uses, `microphone.rs`.
Windows shares a microphone between programs, so the call app doesn't notice.

### Them

`call_sound.rs` asks Windows for the sound of one program and the programs it started.
Microsoft calls this [process loopback](https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ns-audioclientactivationparams-audioclient_process_loopback_params).
It takes the sound before it goes to a speaker or a headset, so it works the same with either, and with the PC's sound turned down.

**Which Windows has it:** Microsoft documents it from build 20348.
Windows 11 begins at build 22000, so every Windows 11 has it.
Scribe doesn't compare build numbers.
It tries, and falls back when Windows says no, because some updated Windows 10 PCs may have it too.

**The fallback** is everything the PC plays on its default output ([loopback recording](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)).
That includes music, other apps and notification sounds, so it is more than the question may have promised:

- `CallSound::captures` says which of the two is running, and the recording's screen has to show it.
- Once a call was captured as one app, it never widens to everything halfway.
  If the app's sound can't be opened again, that is a gap.
- When the call app isn't running any more, Scribe doesn't fall back either.
- A call app set to another output than the default one is not heard in the fallback.

**A call in a browser** (Meet, or Discord in a tab) is played by one of the browser's helper programs.
Windows can only be asked for the whole browser, so sound from other tabs and windows of that browser is recorded too.
The question has to say so when the call app is a browser: "Other tabs that play sound are recorded too."

**Not captured:** protected sound (films and music with copy protection), and programs that take an output device for themselves alone.

### Silence

Windows may deliver nothing at all while nothing plays.
Taken as it comes, an hour with ten minutes of quiet would be a 50 minute recording, and the two sides would no longer match.
`Filler` compares what arrived with the clock and puts in silence of the missing length.
A hole of more than five seconds is not filled: then Scribe itself was held up or the PC slept, and that has to show as a gap.

Digital silence is normal for Them.
Always-on listening treats it as a muted microphone, so an `Input` can now say that its silence is real (`Input::silence_is_real`).
The microphone says no, as before.

## One clock

Both sides run through the existing `Listener`, one each, with the same `Clock`.
A microphone and an output device each count their own seconds, and not quite the PC's.
Every second the listener compares the number of samples with the clock and moves the time of the next ones, so an error never adds up.
A phrase keeps the time it began with.

`tests/call.rs` runs a call of three hours with a microphone that is 0.05 percent fast and an output that is 0.05 percent slow.
Uncorrected, the two sides would be 10.8 seconds apart at the end.
The measured differences are under [Measured](#measured).

## Files

A call has a folder of its own, below the always-on folder:

```text
calls/<call id>/me/audio/<day>/<start>-<phrase id>.opus
calls/<call id>/them/audio/<day>/<start>-<phrase id>.opus
```

- Two sides overlap in time, and the recovery after a crash reads neighboring files of one folder as parts of one phrase.
  Separate folders keep that correct, and keep always-on's own `audio` folder as it was.
- The folder says which side a file is, also when nothing else survived.
- Deleting a call is deleting one folder.
- Size: about 11 MB for an hour of speech, for each side that speaks.
  Silence takes nothing.

## Text and pages

- Each phrase becomes text on its own, in the same queue as always-on phrases.
- Both sides are shown as one conversation, sorted by the start of each phrase, labelled Me and Them.
- Events of one side come in order.
  Those of the two sides don't: a long phrase is told when it ends, after a short one of the other side that began later.
- Several people on the other side are all "Them".
  Telling them apart is a later step.

## How a call starts and ends

1. An app takes the microphone.
   The question that exists today (`crates/scribe-ambient/src/questions.rs`) gets a third answer, **Record this call**.
2. Room listening has closed the microphone by then, as it does for every call.
3. On the yes, the engine writes the call to the database, then makes a `Call` and starts it.
   `Call::new` takes an `Agreed`, which holds when the yes was given, so no code can start one by accident.
4. What was said before the yes is not recorded and can't be brought back.
5. The recording runs until one of these:
   - You press Stop.
   - The call app closes: the end is the moment it closed.
   - The call app lets go of the microphone and doesn't take it back for three minutes: the end is the moment it let go, and what was recorded after it is erased.
     Muting yourself in the app usually keeps the microphone taken.
     In an app that lets go, a mute shorter than that changes nothing, and the recording's notice offers "Still on the call" for a longer one.
   - The PC is locked.

Rules for leaving matter most in a browser: without them the next video you watch would be recorded.

## When something goes wrong

| What happens | What Scribe does |
| --- | --- |
| The output changes, or a headset is plugged in | Them goes on: the app's sound doesn't depend on the output. In the fallback, Scribe notices within a second and moves to the new default output |
| The microphone is unplugged | Me has a gap, Them goes on. Scribe tries again after 1, 2, 5, 10 and then every 30 seconds, with the microphone that is the default by then |
| A headset with a microphone is plugged in | Me stays on the microphone it has. The engine calls `Call::reopen` when the default microphone changes, as it does for always-on listening |
| The PC is locked | Both sides stop, and the phrase being spoken is finished. The call can go on after unlocking, with a gap |
| The PC sleeps | Both sides close. After waking there is a gap, and the call goes on if the app still has the microphone |
| The call app closes | Them ends with "the call app has closed". The engine ends the call |
| Less than 1 GB is free | Both sides stop with the reason, and what was recorded stays |
| A file can't be written | That side has a gap and is tried again. The other side goes on |
| Scribe crashes | At the next start `Call::recover` finishes the open files of both sides. At most about a second is lost. Recording doesn't start again without a new yes |
| One driver hangs | Each side has its own thread, so the other side goes on |

`Reason::NoMicrophone` on the Them side means that the call's sound could not be captured.
The pages must word it that way.

## Speakers instead of a headset

ECHO

## What the later parts must do

### Database (`scribe-ambient-store`)

- A `calls` table: id, app key and name, when the yes was given, start, end, why it ended, and whether one app or everything was captured.
- Two new columns on a phrase: the call, and the side (`me` or `them`).
  A gap needs both too.
- `check_path` allows only `audio/<folder>/<file>` today.
  It needs exactly one more form: `calls/<uuid>/<me or them>/audio/<folder>/<file>`.
- One call is one conversation.
  The five minutes of quiet and the two hour limit don't split it, and nothing said in the room joins it.
- Phrases of the two sides overlap in time.
  Whatever assumes that phrases follow each other has to look at one side at a time.
- Deleting a call erases both sides and the folder.
  Deleting a stretch of time covers both sides.
- At a start, a call without an end is one that Scribe crashed in: `Call::recover`, then store its phrases, then end the call.

### Engine (`scribe-ambient`, `scribe-core`)

- `mic_users.rs` names the call app by its path or package, not by its process.
  `CallSound` needs the process id: of the running processes of that app, the one whose parent is not the same app.
  It is asked again at every try, because an app can restart.
- Room listening stays closed for the whole call, so nothing is recorded twice.
- A dictation during the call is left out of Me, as it is left out of always-on listening today.
  Them goes on.
- Locking and sleeping go to the call as they go to the listener.
- A call counts as you being there: no "Still there?" while it runs.
- Warn after a minute in which Them had no sound at all, since then the wrong thing is probably being captured.

### Pages and tray

- The question: everyone on the call has to agree, what is captured (one app, a browser with its other tabs, or everything the PC plays), and a recommendation to wear a headset.
- The red dot in the tray and on the screen while recording, with Stop in one click.
- Me and Them as labels, and gaps with their reason.

## Tests

No test here needs a sound device, except one.
`tests/call_sound_windows.rs` plays a tone in a second program and captures it.
It runs only on GitHub's Windows machines, never on a PC someone uses, and says so when it is skipped.

## Measured

MEASURED
