# Recording both sides of a PC call

How Scribe records a video call: what the other people say, and what you say, as two separate recordings with one clock.
This page is the design, and it says which part is built.
The plan it belongs to is in [`ROADMAP.md`](ROADMAP.md), under "PC calls and speaker labels" and "Calls".

**Built so far:** the sound, in `crates/scribe-ambient-audio`, and storing it, in `crates/scribe-ambient-store`.
**Not built:** the question, the engine that starts and ends a call, the pages and the tray.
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

- `CallSound` tells its caller which of the two it got (`Captures::App` or `Captures::Everything`), and the recording's screen has to show it.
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
   `Sides::new` takes an `Agreed`, which holds when the yes was given, so no code can start one by accident.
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
| The call app closes | Them ends with "the call app has closed", in the fallback too. The engine ends the call. When Windows doesn't let Scribe watch the app (it runs as administrator), only the microphone rule above ends it |
| Less than 1 GB is free | Both sides stop with the reason, and what was recorded stays |
| A file can't be written | That side has a gap and is tried again. The other side goes on |
| Scribe crashes | At the next start `recover_calls` finishes the open files of both sides and ends the call. At most about a second is lost. Recording doesn't start again without a new yes |
| One driver hangs | Each side has its own thread, so the other side goes on |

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
- The end is then the last thing known of the call: the end of its last phrase or gap.
  Quiet after that is not counted.
- The newest call and those from the three days before it are looked at again at every start, because another program may have held a file.
- Sound that nobody can read keeps a call that would otherwise be empty.
  It isn't shown, and the Keep setting removes it.

## What the later parts must do

### Engine (`scribe-ambient`, `scribe-core`)

What it has to call, in this order:

| When | Call |
| --- | --- |
| At a start | `recover_calls`, after `take_in` and before `AmbientStore::recover`. `Engine::open` doesn't do it yet |
| On the yes | `begin_call`, and only when that worked make the `Call`: without the row, nobody knows whose files they are after a crash |
| Whenever the sound of Them opens | `set_captures`. Once it was everything, the call keeps saying so |
| For each phrase a side tells | `add_call_phrase`, with `call_folder` in front of the audio side's path |
| For each gap a side tells | `add_call_gap`. With the same start it is the same gap, so an open one is closed by telling it again |
| At the end | Stop the `Call`, store everything both sides told, then `end_call` with the moment it ended and why |
| When a call is deleted | If it is still being recorded, stop and end it first, then `What::Call` |

What it has to heed:

- Everything `questions.rs` holds back is erased by its time, on every side.
  So no such stretch may be open while a call is recorded, or the call's minutes go with it.
- "Delete the last 10 minutes" reaches up to now, or half a second less when nothing was heard in it (`last_phrase` in `core.rs`).
  Phrases of both sides have to move that.
- The store never lets a dictation take anything from Them.
  A phrase of Me that belongs to a dictation arrives as `Held`, as one of the room does.
- The text queue needs nothing: `next_pending` has the phrases of calls in it.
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
  `whole_call` has all of it for one call, `calls` lists those of a day, `call_of` says whether a conversation is one, and `side_of` says who said a line that a search found.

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

The store is tested with made-up words (`tests/calls.rs` and `src/erase_tests.rs` in `scribe-ambient-store`).
One test reads the bytes of every file after calls were deleted, and one cuts an erase off at every step.
`tests/calls.rs` in `scribe-ambient` crashes in the middle of a made-up call and starts again, with real files.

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
