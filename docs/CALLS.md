# Recording both sides of a PC call

How Scribe records a video call: what the other people say, and what you say, as two separate recordings with one clock.
This page is the design, and it says which part is built.
The plan it belongs to is in [`ROADMAP.md`](ROADMAP.md), under "PC calls and speaker labels" and "Calls".

**Built so far:** the sound, in `crates/scribe-ambient-audio`, storing it, in `crates/scribe-ambient-store`, the engine that starts, runs and ends a call, in `crates/scribe-ambient`, and what Scribe itself supplies, in `crates/scribe-core`: the setting, the words, the answers and finding the call app's process.
The screens are in the native app (`native/`): the switch on the Listening page, the card, the red mark, the tray and the call on the Timeline.
The setting does nothing in an app without them (`Host::records_calls`), which is the Tauri app.
**Nobody has recorded a real call with it yet.**
The steps for that are in [`V1_WINDOWS_QA_CHECKLIST.md`](V1_WINDOWS_QA_CHECKLIST.md), under "Recording a call".

## What it does

- **Them** is what the call app plays.
- **Me** is the microphone.
- The two are never mixed: not while recording, not on disk, not for the speech engine.
- Nothing joins the call, and nothing is sent anywhere.
- It is sound only, no picture.
- It asks every time, because everyone on the call has to agree.
  Before the yes nothing is opened and nothing is saved.
- It is off until the user turns on "Ask to record calls" (`callsAsk`), which is a switch of its own: it works with all-day listening on, paused, off or never set up.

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

- `CallSound` tells its caller which of the two it got (`Captures::App` or `Captures::Everything`), and the recording's screen has to show it.
- Once a call was captured as one app, it never widens to everything halfway.
  If the app's sound can't be opened again, that is a gap.
- When the call app isn't running any more, Scribe doesn't fall back either.
- A call app set to another output than the default one is not heard in the fallback.

**A call in a browser** (Meet, or Discord in a tab) is played by one of the browser's helper programs.
Windows can only be asked for the whole browser, so sound from other tabs and windows of that browser is recorded too.
The question has to say so when the call app is a browser: "Other tabs that play sound are recorded too."

**Which process it is.**
The list of who has the microphone names an app by its path, or by its package when it comes from the Store.
Such an app is many processes with one name.
`ambient/calls/process.rs` in `scribe-core` picks the first one, which all its others come from, and `platform/windows/call_app.rs` asks Windows.

- A parent that has ended may have left its number to another process.
  One that started later than its child is not its parent.
- When the first process ends and others go on, the oldest that is left counts as the first.
  Sound of another part of the app is not captured then.
- Two copies of one app have the same name in the list.
  Windows says which processes have a microphone open right now (its audio sessions), so the copy with the microphone is taken.
  Muted in an app that lets go, it stays with the copy it had.
  When Windows doesn't say, it is the oldest copy, which can be the wrong one.
- An app that starts again during the call is found as its new process.
  When Scribe looks in the moment between, the app has closed, and that ends the call.
- An app that updates itself into another folder, as Discord does, is another app in the list and is asked about again.
- Scribe can look at most apps that run as administrator, but not at all of them.
  One it can't look at is `Unknown`.
  So is a call in such a copy when Scribe could look at another copy.

**When it has closed.**
`Closed` ends the call, so Scribe says it only of an app it has seen running, and only when none of its processes is left.
It is `Unknown`, and the microphone decides, when:

- a process with the app's file name can't be looked at, or ended while Scribe looked,
- a program with the same file name runs from another folder, because that can be the same path written in another way,
- Scribe never saw the app running.

It reads names, paths and start times of processes, and no window titles or command lines.
Nothing of it is in the log.

It is asked once a second during a call.
On a GitHub machine with 137 processes, one question took 3.2 ms of one processor core, in an unoptimized build.
That is about 0.3 percent of one core.
A PC with more processes needs more, about in proportion.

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
   The question about it (`crates/scribe-ambient/src/questions.rs`) has a third answer, `Answer::RecordThisCall`: **Record this call**.
2. Room listening has closed the microphone by then, as it does for every call.
3. On the yes, the engine writes the call to the database, and only when that worked it opens both sides.
   `Sides::new` takes an `Agreed`, which holds when the yes was given, so no code can start one by accident.
4. What was said before the yes is not recorded and can't be brought back.
   What always-on listening held back since the app took the microphone is erased.
5. A late click starts nothing: the question has to be the one that is asked now, and its app must have the microphone.
6. The recording runs until one of these:
   - You press Stop.
   - The call app closes: the end is the moment it is noticed, within about a second.
   - The call app lets go of the microphone and doesn't take it back for three minutes: the end is the moment it let go, and what was recorded after it is erased.
     Muting yourself in the app usually keeps the microphone taken.
     In an app that lets go, a mute shorter than that changes nothing, and the recording's notice offers "Still on the call" for a longer one.
     That holds until the app takes the microphone again.
   - The PC is locked.
     Unlocking never goes on with it.
   - "Pause for a guest": the guest is in the room and has not agreed to anything.
   - Listening is paused or turned off, or its setup is gone.
     Whoever turns the microphone off means all of it.
   - The call is deleted.
     It is stopped and ended first.
   - Less than 1 GB is free, both sides broke, or Scribe closes.

Rules for leaving matter most in a browser: without them the next video you watch would be recorded.

The first end counts.
When the app has let go of the microphone and nobody said "Still on the call", the call was over at that moment, whatever ends it later, also a crash.
Only Stop and "Pause for this call" are about the call itself, so they count from the click.

### With all-day listening off

"Ask to record calls" is on, and listening is off, paused or was never set up:

- Scribe reads Windows' list of which apps have the microphone, and nothing else.
  No microphone is open.
- When an app has had the microphone for about three seconds, Scribe asks, with two answers: "Yes, record this call" and "Not this call".
  Windows' list doesn't say what an app does with the microphone, so a sound recorder is asked about like a call.
  An app that Windows can't name can't be recorded, and is not asked about.
- Only a call that got its yes is heard, from the yes to its end.
  A dictation is on the Timeline only when it was made during the call.
- "Are you still here?" and the pause when nobody is at the PC belong to listening, and don't appear.
  A locked PC still ends the call.
- "Pause for a guest" ends the recording.
  Without listening there is no microphone to open again, so nothing is asked after it.
- Turning the switch off ends the call that is recorded, and nobody is asked any more.
  With listening on, a call is then asked about with the two answers it always had.
- What was recorded is stored where the Timeline is, and the same Keep rules, "Delete all" and undo count for it, also after the switch is off again.
  For that the engine opens at the start of Scribe if anything is stored, and then it reads neither Windows' list nor the state of the PC.
- With the switch off and listening never set up, nothing exists: no engine, thread, folder or microphone.
- No backup of Scribe's takes recorded calls, as it takes nothing else from the Timeline.
  Only a dictation made during a call is in History too, and is backed up from there.

**The key that turns listening on and off** (Ctrl+Alt+L) always means "stop" while a call is recorded, and never opens anything then:

| The call is recorded with listening | The key |
| --- | --- |
| On | Pauses listening and ends the call |
| Off or paused | Ends the call, and listening stays as it was |
| Never set up | Does nothing: Windows doesn't know the key before the setup |

Pressed again after that, it turns listening on, and the call is asked about once more.
Turning listening on in another way (the switch, the tray, the end of a timed pause) lets the recording go on, and the room is heard after it.

### The room during and after a call

- Always-on listening stays closed from the yes until both sides of the call are closed.
  If one side doesn't answer, the room stays closed and the status says that the microphone may still be open.
- Afterwards it is as it was: listening, paused or away.
- After Stop, and after any other end while the app still has the microphone, the room doesn't hear the rest of that call.
  It comes back when the app lets go.
- After a lock or a guest, the call is asked about again.
  That yes was for who was there then.
- When another app takes the microphone during a call, both sides close until somebody answers for that app too.
  That is a gap, not the end.
  Only one call is recorded at a time.

## When something goes wrong

| What happens | What Scribe does |
| --- | --- |
| The output changes, or a headset is plugged in | Them goes on: the app's sound doesn't depend on the output. In the fallback, Scribe notices within a second and moves to the new default output |
| The microphone is unplugged | Me has a gap, Them goes on. Scribe tries again after 1, 2, 5, 10 and then every 30 seconds, with the microphone that is the default by then |
| A headset with a microphone is plugged in | When the default microphone changes, the engine closes Me and opens it again with the new one, as it does for always-on listening. Them goes on |
| The PC is locked | Both sides stop, the phrase being spoken is finished, and the call ends. After unlocking it is asked about again |
| The PC sleeps | Both sides close. After waking there is a gap, and the call goes on if the app still has the microphone |
| The call app closes | Them ends with "the call app has closed", in the fallback too. The engine ends the call. When Scribe can't be sure (Windows doesn't let it look at the app, for one), only the microphone rule above ends it |
| Less than 1 GB is free | The call ends with the reason, and what was recorded stays |
| A file can't be written | That side has a gap and is tried again. The other side goes on |
| Scribe crashes | At the next start `recover_calls` finishes the open files of both sides and ends the call. At most about a second is lost. Recording doesn't start again without a new yes |
| One driver hangs or its thread dies | Each side has its own thread, so the other side goes on. The side that died stays silent for the rest of the call. When both died, the call ends |
| The database can't be written | On the yes: nothing is opened, and the question stays. Later: the sound is saved, and what both sides told waits in line, the end behind it |

`Reason::NoMicrophone` on the Them side means that the call's sound could not be captured.
The pages must word it that way.

## Speakers instead of a headset

With speakers, the microphone hears the other people too, so their words land on both sides.
Scribe does **not** remove that copy, and the answer stays what the roadmap says: wear a headset, and the question recommends it.

A cheap way to drop the copy was tried and did not hold up, so it was not built.
The idea was to drop a phrase from Me when it is nothing but what Them played a moment before.
For each phrase it finds the delay between the two sides, works out the best filter from Them to Me, and looks at the 200 ms it explains worst.
If even those are explained, nobody at the PC spoke.

It ran on made-up rooms: a speech from this repo as the other side, echoes of 0.15 to 0.4 seconds, 20 to 250 ms of delay, noise, clocks up to 0.003 percent apart, and both sides through the same Opus files.
There were 60 phrases of each sort, and in some of them a person at the PC says one word over the other side.

| Room | Copies dropped when no word may be lost | Words lost when 90 percent of the copies are dropped, for a word as loud as the copy | The same for a word at half its level |
| --- | --- | --- | --- |
| Plain | 5 percent | 7 percent | 18 percent |
| Speaker that distorts | 5 percent | 10 percent | 20 percent |
| Microphone with automatic level | 7 percent | 85 percent | 87 percent |
| Microphone with noise suppression | 7 percent | 73 percent | 82 percent |

So it either drops almost nothing or loses words you said.
Losing your words is worse than seeing theirs twice.
Even in the best room (no difference between the clocks, a very short echo) it dropped only 40 percent when no word may be lost.

What did hold up is noticing that speakers are on.
The match between the two sides was at least 22 for every copy and at most 5.2 for a person speaking with a headset on, in all four rooms.
That needs clocks that are nearly the same: with up to 0.02 percent between them and longer echoes, some copies matched at only 6, too close to a person speaking.
A later part could use it, over several phrases, to say "Your microphone hears the call. A headset keeps the two sides apart."
It is not built.

Two other ways were not tried:

- Comparing the texts: words on Me that Them said at the same moment.
  It needs the speech engine, and it is the one to try next.
- The echo cancellation some Windows PCs offer for microphones.

## In the database

Built, in `crates/scribe-ambient-store` (`src/calls.rs`), since version 5 of the database.
An older Scribe refuses to open a database of a newer version, so nobody can go back to one from before it with the same folder.

**What is stored**

- The `calls` table has one row for each call: its uuid, the app's key and name, when the yes was given, the start, the end and why it ended, and whether one app or everything was captured.
- A phrase and a gap name their call and their side, `me` or `them`.
  The database refuses one without the other.
- The path of a phrase's file is `calls/<uuid>/<me or them>/audio/<folder>/<file>`.
  `check_path` accepts this form and the room's `audio/<folder>/<file>`, and nothing else.
  A phrase can't have a file of another side or another call.

**One call is one conversation**

- Neither quiet nor the two hour limit splits it, nobody can split or join it by hand, and nothing said in the room gets into it.
- Talk in the room goes on around a call as it does around a dictation: what was said just before and just after a short call can be one conversation.
- The two sides overlap in time.
  The Timeline, a search and the text queue put phrases in the order they began.
  A line of a call in a note begins with "Me: " or "Them: ".
- What one side missed is not in the Timeline's own list of stretches without listening, because the other side may have been heard.
  `whole_call` has it.

**The end of a call**

- The first end counts.
- A phrase that was mostly said after the end is erased on both sides, also one that is stored later.
  One that was mostly said before it stays whole.
- A call in which nobody spoke is not kept.

**Deleting**

- Deleting a call (`What::Call`) erases both sides, their text, the search entries, the row with the app's name, and the folder with everything in it.
- A dictation made during the call is the user's own and stays, without the call's sound of it.
- Deleting a stretch of time covers both sides, also what is still being said.
- When the last phrase of a call that is over goes, for whatever reason, the call goes too.
- Undo brings back all of it.
  Erasing that was interrupted is finished at the next start.
- Only the uuid of a deleted call is remembered, so its folder is erased again if a backup brings it back.
- The Keep setting counts for calls as for the rest.
- A folder under `calls/` that the database has never heard of is left alone.

**After a crash**

- `recover_calls` in `crates/scribe-ambient` finishes the files, stores the phrases and ends the call as `crashed`.
  `Engine::open` does that before `AmbientStore::recover`, which gives up phrases without a file.
  When it fails, always-on listening starts all the same, and the next start tries again.
- A call whose app had let go of the microphone ends at that moment instead: a crash is no "Still on the call".
- The end is then the last thing known of the call: the end of its last phrase or gap.
  Quiet after that is not counted.
- The newest call and those from the three days before it are looked at again at every start, because another program may have held a file.
- Sound that nobody can read keeps a call that would otherwise be empty.
  It isn't shown, and the Keep setting removes it.

## For the pages

Everything here is on `core.listening()` (`crates/scribe-core/src/ambient/mod.rs`), and the types are in `ambient/on_calls.rs`.
No call waits for the engine, so the window's thread may make them all.
The words are in those types already, so the card, the mark, the tray and the pages say the same.

**Turning it on for the app**

`Host::records_calls` says whether this app has the screens.
It is no by default.
The native app's host says yes, because it has the card, the red mark with Stop and the switch.
In tests, `RecordingHost::record_calls()` does it.

**The switch "Ask to record calls"**

- Read `settings.calls_ask`.
- Set it as any other setting: `settings_store::patch_settings_now(core, {"callsAsk": true})`.
  It works at once, and it needs no setup of listening.
- `listening().calls_state()` says what came of it: `Off`, `Opening`, `On`, or `CannotStart(why)`.
  For the last, show `why.text_for_calls()` and `why.help()`, with "Try again" (`listening().try_again(core)`).

**What to show**

`CoreEvent::Calls(Calls)` (`scribe:calls`) is sent whenever it changes, and never when `records_calls` is no.
`listening().calls()` is the same as it is right now, for a page that opens.

| Field | What to do with it |
| --- | --- |
| `question` | The card. Show `title`, the buttons in `answers` in that order, and `hint` below them |
| `recording` | The red mark and the tray, as long as it is there |
| `problem` | A sentence to show as a warning: the microphone may still be open |

**The card**

- Each answer has a `label`, what it `saves`, and maybe a `warning` (a browser's other tabs).
- A click is `listening().answer_call(question.number, answer.choice, done)`.
  A late one does nothing.
  `done` is told when the answer could not be taken: the question is still there then, and the card says `NOT_ANSWERED`.
- With listening on there are three answers, with listening off two.
  While a call is recorded and another app takes the microphone, the card asks about that app, with two answers, and `recording.paused` is true.
  Then `question.words` says that the recording waits; otherwise there are none.
- The card goes when `question` is gone, for whatever reason.
- A question about a call is only here, also with listening on.
  `Shown::question` has it only in an app that can't record calls.
- With listening off or paused, the tray and the mark of listening know nothing of it.

**While a call is recorded**

- `recording.since_ms` is for the running time on the mark, and `recording.text` is for the tray ("Recording Discord since 7:32 PM").
- "Stop" is `listening().stop_recording(recording.id, done)`.
  `done(false)` means that the microphone may still be open, and the card says so (`not_stopped`).
- `recording.saves` says what is saved.
- `recording.notices` are the cards about what is wrong, the most urgent first.
  Each has a `kind`, a `title`, `words` and one `button`.
  For `StillOnTheCall` the button is `listening().still_on_the_call(recording.id)`.
  For the others it only closes the card: keep the `kind` closed until it is missing from the list once.
- With listening on, `Shown` says "Paused" for the call meanwhile, because the room is not heard.
  Look at `recording` first.
- The buttons name the call, so a late click never touches the next one.

**How the native app shows it**

- `native/src/on_screen.rs` puts `Shown` and `Calls` together for the mark, the card, the tray and the Timeline: a recorded call comes before anything else, then a problem, then what listening does.
  It has no words of its own about calls.
- The card is never activated, so Enter and Space in another app can't reach it.
  For half a second after it comes up or changes, a click on it does nothing, and each such click starts the half second again.
- An answer that failed brings the card back with `NOT_ANSWERED`.
- The mark has "!" or "?" at once.
  The card about a missing side, or about a recording that waits, comes after two seconds, because plugging in a headset takes a moment.
- OK puts a card away until its reason is gone and back.
  The silence of the others and "everything your PC plays" are said once per call.
- The red mark is there also with "Show the listening mark" off, and over a full-screen app.
  Cards wait there.
- On the Timeline a side that was missing for less than five seconds is not listed, and what both sides missed for the same reason is one row.

**The Timeline without listening**

- `status()`, `shown()`, `question()` and `start_state()` are about listening only, and say "not set up" when only calls are recorded.
- `listening().engine()` is there all the same once the switch is on, or when something is stored, and reads days, searches and deletes as ever.
  So the Timeline shows a day when there is an engine, and offers "Set up listening" beside it, not instead of it.
- Me and Them are labels, and gaps have their reason.
  `whole_call` has all of it for one call, `calls` lists those of a day, `call_of` says whether a conversation is one, and `side_of` says who said a line that a search found.
- `Reason::NoMicrophone` on Them means that the call's sound could not be captured.
- The Timeline's own list of stretches has "on a call" for the time the room was closed.
  Over a recorded call that must not be shown, because the call itself is there.
- Delete a call with `Engine::delete_call`, which also stops one that is still recorded.
  `Engine::undo` brings it back as with any other delete, and it doesn't go on.
- `Listening::delete_everything` deletes the calls with the rest.
  The switch stays as it is.

## Tests

No test of the sound needs a sound device, except those in `tests/call_sound_windows.rs`.
One captures a program that plays nothing.
The other plays a tone in a second program and captures it, with the pause in the tone.
They run only on GitHub's Windows machines, never on a PC someone uses, and say so when they are skipped.

In December 2026 those machines have no output device.
Capturing one app opens there all the same, and the first test passes with it.
The tone test is skipped, so **nobody has heard this capture real sound yet**.
Neither has the fallback run anywhere.
Before a user can reach this, a person has to record a real call on a real PC: with a headset, in a browser, with the headset plugged in halfway, and with the app closed at the end.

**A small program for the first try** is in `crates/scribe-ambient-audio/examples/try_call.rs`.
It hears one app and the microphone for 20 seconds with the code that records calls, and prints only numbers: whether it got the app alone or everything the PC plays, how loud each side was in every second, and what was missed.
It asks for a yes first, saves no sound and prints no words.
The workflow "Call trial" builds it, and `try_call.exe` is in the files of its run (`try-call`).
During a call in Discord, run `try_call.exe discord` in a terminal.
It doesn't try the rest: the voice detector, the text, and whose voice is whose.

The store is tested with made-up words (`tests/calls.rs` and `src/erase_tests.rs` in `scribe-ambient-store`).
One test reads the bytes of every file after calls were deleted, and one cuts an erase off at every step.
`tests/calls.rs` in `scribe-ambient` crashes in the middle of a made-up call and starts again, with real files.

`tests/recording.rs` in `scribe-ambient` runs the engine with made-up devices, a made-up clock, and real files and a real database:

- Each way a call starts and ends, and that nothing is opened or written before the yes and nothing recorded after the end.
- The made-up microphone refuses to be opened twice, so the room and a call can't be heard at the same time without a test failing.
- One test copies the folder right after the yes and then every 0.3 seconds of a call, and starts Scribe from each copy as if it had crashed there.
  Every sound has its row, no call goes on, and nothing is recorded again.

`tests/only_calls.rs` there has listening off, paused or never set up: what is heard, what the key does, how a call ends, what is kept, and a crash.

`ambient/tests/only_calls.rs` in `scribe-core` does it in a whole Scribe with its settings, and looks at what the pages are told.
It also looks for every thread, file and device that must not be there while the switch is off.

`tests/running.rs` records a call with the real threads.
None of them has a real call app, microphone or Windows in it.

Which process an app is, is tested in `scribe-core` with made-up lists of processes, and on GitHub's Windows machines with real ones: a program of the test's own that starts others, ends, starts again and runs twice.
**No real call app was tried**: no browser, Discord, Zoom, Teams or app from the Store, and no app that runs as administrator.
Nor was it tried with a real microphone which of two copies has it.

## Measured

From `tests/call.rs`, a simulated call of three hours with a knock on both sides every minute:

| | Largest error |
| --- | --- |
| Me against the real time | 2.1 ms |
| Them against the real time | 5.9 ms |
| Me against Them | 5.8 ms |
| Me against Them with the correction taken out | 5,561 ms |

The test allows 50 ms.
Within one phrase the samples are counted, not corrected, so the end of the longest one (25 seconds) can be another 12.5 ms off on each side with devices as bad as these.
Real devices are usually much better.
These are made-up devices: how far apart a real microphone and Windows' own capture begin was not measured.
