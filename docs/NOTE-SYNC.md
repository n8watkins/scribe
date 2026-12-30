# Notes on every device: the design

This is a design, not a description of the app: section 8 lists the pull requests that build it, and until number 9 nobody can turn it on.
Notes spoken on a PC or a phone go to one private GitHub repository, and every device shows the notes of the others.
It covers "Notes on every device" in [`ROADMAP.md`](ROADMAP.md): first the PC, later an Android app that reads and writes the same files.
Build with the names and texts here as written; change this file first if one must change.
Code references are to `main` at `1f18fd4c`, and to pull request 396 at `966634f7`.
Numbers in brackets are GitHub's own pages, listed at the end.

**In short**

- Each device writes only in a folder of its own, `notes/<device>/`. Nobody else writes there, so nothing is overwritten.
- A day stays one Markdown file that reads well on GitHub. Each note carries its id in a hidden comment.
- A deleted note leaves a line with its id. Only that line deletes a note elsewhere; a missing or empty file never does.
- Notes from other devices go into a table of their own on the PC, so no code can upload, change or count them by mistake.
- GitHub never changes or deletes a note that was made on this device.
- One new switch, off for everybody, also for those who already have the backup on.

## 1. What the backup does today

All of it is in `crates/scribe-core/src`.

| Question | Answer, and where |
| --- | --- |
| Files | Notes: `YYYY-MM/YYYY-MM-DD.md` at the top of the repository. Dictations, with their own switch: `transcripts/YYYY-MM/YYYY-MM-DD.md`. Replacements: `scribe/replacements.txt`. `github_backup.rs`: `sync_days`; `note_sync.rs`: `REPLACEMENTS_PATH` |
| Format | `# June 12, 2026`, then for each entry `**3:51 PM**`, the text, and a note's summary as `>` lines. No id, seconds, time zone or device. `render_daily` |
| Which day | The PC's time zone at the moment of the backup, not of the recording. `day_of`, `format_time` |
| Rebuilding a day | Every entry here is written, and one that only the file has stays. They are matched by time and words, then by words alone. `day_file.rs`: `merge` |
| Editing and deleting | `update_transcript` and `delete_transcript` keep the day, time and a hash of the old words, 10,000 at most, for every repository this computer was connected to. The next backup takes that entry out of the file, and it is kept until the file is known not to hold it. `db.rs`: `leaves_github_too`; `day_file.rs`: `Removed` |
| Clearing and age limits | Not recorded, on purpose: the backup outlives them. `db.rs`: `clear_confirmed`, `enforce_notes_retention` |
| Conflicts | Each file is read, then written with its `sha`. If it changed in between, it is read and merged once more, then left for later. `update_file` |
| Cost | The first backup after a start reads every day's file. After that, one listing shows which files changed. The listing's `truncated` is not looked at; a file it doesn't name is simply read. `DaysSeen`, `file_shas` |
| Limits | Files over 1 MB are read as raw text, and an unreadable file is never overwritten. A file GitHub refuses waits an hour and holds up no other. `get_file`, `LEAVE_REJECTED` |
| When | 3 seconds after a dictation, a note, a deletion, a correction, a changed replacement or a connection, at the start when a deletion still waits, and with "Sync now". After a failure 1 minute later, then longer, up to 30, or when GitHub says. There is no timer. `DEBOUNCE`, `WAITS`, `worker_loop` |
| Repository | Must exist and be private, checked before every backup. A public or internal one is refused. `ensure_repo`, `repo_is_private` |
| Sign-in | A GitHub App with the device flow, no client secret, tokens in the system's credential store. No scope is asked for: the app's permissions and the repositories it is installed on decide. `github_oauth.rs` |
| Disconnect | Signs out, empties the repository's name and turns both switches off. `disconnect`, `reset_after` |

**A corrected note.** Pull request 396 lets the user fix a word in History, in notes too.
It goes through `assistants/suggestions.rs`: `fix`, `change_words`, `update_transcript`, so the old words leave the file and the new ones are written, like any edit.
Until pull request 1 of section 8 nothing told the backup, so the change waited for the next dictation, note or "Sync now".
Now an edit, a word fix, a deletion and a restore that replaces entries each call `notify`.

**Two more gaps** that pull request 1 closed:

- After a change of time zone, a deleted entry's day and time no longer matched the file, so its words stayed on GitHub.
  Scribe now remembers the time zones it backed up in, and looks for the entry on the day and at the time it has in each, and in the one it was recorded in (`github_backup/zones.rs`, `removal_of`, `merge`).
- An entry deleted while no repository was set was not recorded, so it stayed on GitHub after connecting again.
  Scribe now remembers the repositories it was connected to, and what is still to leave each of them (`leaves_github_too`, `remember_github_repo`).

The new files need neither, because a deletion goes by the note's id and is always recorded.

## 2. The files

```text
notes/pc-k3v7x2qa/README.md
notes/pc-k3v7x2qa/2026-12/2026-12-28.md
notes/phone-7hd2mw4c/README.md
notes/phone-7hd2mw4c/2026-12/2026-12-28.md
```

**The device.**
The folder is the device's identity: `pc` or `phone`, and 8 random characters from `a-z2-7`.
It never changes, and is kept in the database's `settings` table under `note_device`, not in the app's settings.
The name people see is in `README.md`, "PC" or "Phone" at first, and "PC 2" if that is taken.
The user can change it; Scribe never takes it from the computer, whose name often holds a person's.

```markdown
<!-- scribe-device {"format":1,"name":"Phone"} -->
# Phone

Scribe on this device writes the notes in this folder.
Change or delete them there, in Scribe. What you change here is not followed.
```

**A day.**

```markdown
<!-- scribe-notes {"format":1} -->
# December 28, 2026

<!-- note {"id":"tx_6f1c0d5e8a2b4c7d9e0f1a2b3c4d5e6f","made":"2026-12-28T20:51:07.482Z","offset":-300,"rev":1,"from":"spoken"} -->
**3:51 PM**

Call the plumber about the kitchen tap.

<!-- summary -->
> Errand: plumber, kitchen tap.

<!-- removed {"id":"tx_0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d"} -->
```

- **GitHub hides HTML comments** [1], so a person sees the date, the times and the words.
- **The id** is the one Scribe already gives an entry (`Transcript::new_last_buffer`): `tx_` and a random UUID. The phone makes its own the same way. Allowed is what `import.rs`: `valid_transcript_id` allows.
- **Times:** `made` is `created_at` in UTC, exact. `offset` is the minutes from UTC where the note was made, or this device's for an older note that doesn't have it. Both fix the note's file and its visible time once, when it is first written, so traveling never moves it.
- **`rev`** starts at 1 and goes up by one with every change of the words or the summary.
- **`from`** is `spoken`, `combined` or `assistant`, with `saved_by` for an assistant, and is left out when Scribe doesn't know. The assistants' rules need it (section 5). `started` and `stopped` follow when known.
- **Titles:** notes have none today, so the visible time is the heading. A key a reader doesn't know is ignored, so a title can come later without a new format.
- **The order** is by `made`; `removed` lines come last. They stay for good, because a device can be offline for a year.

**Read back exactly.**
A note's text runs from the blank line after its visible time to the next line that starts with `<!-- note`, `<!-- summary` or `<!-- removed`, or to the end.
The words written are the text without blank space around it, with `\n` line ends and no control characters except tab and line break; that form is what comes back.
Three rules keep a text from looking like the format:

1. A text line that starts (after spaces, tabs and any number of `\`) with `<!--` gets one more `\` before it, and a reader takes one away. GitHub shows `\<` as `<`.
2. In the comments' JSON, `<` and `>` are written as `\u003c` and `\u003e`, so no value can end the comment.
3. The visible date and time are for people. Readers never look at them.

Other Markdown in a text stays as it is, as today; an odd heading can look strange on GitHub but is read back right.

**Format version.**
`format` goes up only when an old reader would get it wrong.
A higher one is not read and not written over; what was brought in before stays, and the page says that a newer Scribe is needed.

**Files from today's versions.**

- They stay where they are. Nobody imports them: without ids, a note could come in twice, and without a device nobody could say whose it is.
- Once the switch is on, this PC writes all its notes into its own folder, the old ones too, and adds nothing more to the old files.
- It still takes a deleted or edited note's old words **out** of the old files, with today's `merge` and an empty "here". Otherwise a deleted note would stay readable there.
- Notes that are only in the old files, because an age limit or "Clear all notes" took them off the PC, stay on GitHub only.

**A PC with an older Scribe** on the same repository goes on writing the old files and never touches `notes/`.
Its notes reach the other devices once it is updated and its switch is on.
Dictations and `scribe/replacements.txt` keep today's way in every version.

**Ruled out:** ids in today's files (an older Scribe drops the hidden lines when it merges); one file per note (unpleasant to read, and thousands of requests); a JSON copy beside the Markdown (two truths); a shared index file (every device would fight over it).

## 3. Sending and bringing in

One worker does both, the one in `note_sync.rs`, under its present lock. A **round** is:

1. **Ask what is new.** `GET /repos/{owner}/{repo}` says whether the repository is still private, and its number (`id`). `GET /repos/{owner}/{repo}/commits/HEAD` with the media type `application/vnd.github.sha` gives the newest commit [2]. Both are sent with `If-None-Match`, and a 304 answer doesn't count against the hourly limit [3].
2. **Nothing new, nothing to send:** done.
3. **List that commit's files once** (`git/trees/<commit>?recursive=1`) and compare each `sha` under `notes/` with the one kept from last time.
4. **Read the changed files** by that `sha` (`git/blobs/<sha>` [14]), the newest day first, at most 500 in a round; if some are left, the next round follows at once. This device's own folder is included: a file there that changed since this device last sent it shows a restored copy, a crash or a change by hand (below, and section 4). What arrives must give the same `sha` when it is counted here, or it is not used: a file cut off or damaged on the way can look whole (`tests/note-files/README.md`). Each file's notes and its `sha` are saved in one database transaction.
5. **Send** this device's changed days, the newest first, one at a time. A day is read first: a note in it that an age limit or "Clear all notes" took off this PC stays in the file. If it holds something this Scribe can't read (`DayNotes::unread`), the old words stay in the repository's history, and the page names the file.
6. **Keep the commit** as seen, only if every file was read.

Bringing in always comes first, so a device knows what the others hold before it writes.

| When | A round starts |
| --- | --- |
| A note is saved, changed or deleted | After 3 seconds, as today |
| The switch is on and Scribe runs | Every 5 minutes |
| History opens | At once, if the last one is over 30 seconds ago |
| "Sync now" | At once |

**Rate limits.**
A signed-in user has 5,000 requests an hour, shared with their other apps [4].
An idle hour here is 24 requests that normally all answer 304.
A round with news costs one listing and one request for each changed file.
Writing is limited to 80 requests a minute and 500 an hour [4], and GitHub asks for a second between writes [3].
So the first upload sends one day's file a second: someone with more than 500 days of notes needs more than an hour, and today's waits (`refusal`, `Retry`) carry it on by themselves.
After a refusal nothing at all is asked, not even whether something is new, until GitHub's own wait is over, or for a minute when it names none [3].
A round that lasts longer than 5 minutes asks again whether the repository is private, and whether it is still the same one, before its next request.

**What can go wrong**

| Case | What happens |
| --- | --- |
| Offline | The note is safe in the database. Rounds fail quietly and wait longer each time, up to 30 minutes, as today |
| A crash while bringing in | Finished files are kept, the commit is not marked as seen, and the next round does the rest. Doing a file twice changes nothing |
| A crash while sending | One transaction saves each note's new `rev` and forgets the file's `sha`, **before** it is sent. So the next round looks at that file again, and finds it right or sends it |
| Two devices write at once | They write different files, but GitHub can still refuse one with 409. After a short random wait the file's `sha` is read. If it is still the one this device knew, the file is sent again, up to three times, then in the next round. If the file itself changed, it is not written over: the next round reads it first, as it may hold words nobody has read here. If it is already what was sent, only GitHub's answer got lost |
| The listing is cut off (over 100,000 files or 7 MB [5]) | Each device's folder is listed on its own, by the `sha`s on the way to it, for up to 50 devices (section 6). If one is cut off too, or there are more, the round says so and marks nothing as seen |
| An empty repository | GitHub answers 409 [6]. That counts as "no files", and the first note creates them. A repository that isn't ready yet gives the same answer; taking it for empty loses nothing, because a missing file deletes no note and a file that is there is not written over |
| The same repository after a disconnect | The device keeps its folder, and imported notes stayed in History. The first round catches up, deletions too |
| Another repository, or a new one with the old name | Its `id` differs, so all the kept `sha`s are dropped, and everything of this device is written there. The old repository is not touched |
| The switch is turned off | Both directions stop. Imported notes stay. "Back up notes" goes back to today's files. A note deleted meanwhile is still marked, and leaves this PC's folder and the other devices once the switch is on again; until then its words stay there |

**A restored or copied data folder.**
It thinks it is the same device, but knows less.
Scribe notices when its own folder holds a note id it never sent, a higher `rev`, or a `removed` line it didn't write.
Then it takes a new folder and a new name ("PC 2"), and the old folder becomes just another device.
Notes made after the copy come back that way, and two PCs that share one copied folder separate by themselves.
A note that another folder already holds is not written again until it is edited here, so nothing appears twice.
Every id ever sent is remembered in `sent_notes`, also after "Clear all notes".
So a note cleared here doesn't come back from the old folder: it comes in as `hidden`.
Which of two PCs moves out depends on who first sees the other's file, so it can be the original that becomes "PC 2".
Once the old folder is gone from the repository, or another repository is connected, no folder holds those notes any more, and this device writes them in its own.

**The same id in two folders:** a `removed` line in any folder wins, then the highest `rev`.
With the same `rev`, the copy that came first stays.
An edit here takes the highest known `rev` plus one.
A note whose `rev` is already the highest there is (4,294,967,295, which only a file changed by hand can bring) can't be edited for the others any more: the page names it, and it can still be deleted everywhere.

## 4. Changing and deleting

A note is changed or deleted where it was made, and the others follow.
**Two rules hold everywhere:** nothing from GitHub changes or deletes a row in `transcripts`, and only a `removed` line removes an imported note.

| What a device sees | What it does |
| --- | --- |
| A higher `rev` | Shows the new words. The note keeps the time it first came with, and one that was `combined`, or didn't say where it is from, stays so |
| A `removed` line | Drops the note's text and keeps the id, so it can never come back, whatever a file says later |
| The same `rev`, other words | Somebody changed it by hand on GitHub: keeps the words it has. The device that made the note writes its words back with a higher `rev`, so one that first saw the changed words gets the right ones |
| The note is not in the file, and there is no `removed` line | Keeps the note |
| The file is missing, empty or broken | Keeps the notes; the page names a broken file |
| The device's folder is gone, or the repository is empty | Keeps the notes. Each device writes its own files again |
| A new id written by hand into a file | Brings it in, if its line is complete |

**How a device finds its own changes.**
`sent_notes` holds the `rev` and a hash of what was last sent.
A round compares it with the note as it is now, so an edit is found whoever made it: the word fix of pull request 396, the Tauri app, or an older Scribe in between.
A deletion can't be found that way, because an age limit removes rows too.
So `delete_transcript` marks the id as removed, and only that mark writes a `removed` line.
It marks every deleted note, also when nothing is shared yet, because a copy of the data folder may have sent it.
The line is written once the note is known to be in a folder of the repository, so turning the switch on doesn't list every note ever deleted here, and an assistant's note undone within its 10 minutes leaves nothing on GitHub.
A note deleted by an older Scribe has no mark and stays on the other devices.

**Kept on purpose:** "Clear all notes" and "Keep notes for" work on this PC only, as today.
The repository and the other devices keep their copies.

**A note made a dictation** (History, "Make this a dictation") is a deleted note to the other devices: dictations are never shared, so it is marked as a deleted one is, and its `removed` line is written.
It stays on this PC, with its text and audio.
Made a note again before that mark was sent, it is the same note and the mark goes.
Afterwards its id can't come back anywhere, so it gets a new one and is a new note to the others.
A dictation made a note is a new note like any other.

**Restoring an export** can bring a deleted note back to this PC.
Its `removed` line stays, so it lives on this PC only.
The same goes for one that a restored data folder still has.

**A deleted note's words stay in the repository's history.**
Deleting writes a new version; the old one can still be opened.
Removing it for good means rewriting the history or deleting the repository, and copies elsewhere remain [7].
The page says so in plain words.

## 5. The database, and where imported notes show

One migration, `007_device_notes.sql`, version 7.
Version 6 is the assistants' and is the current `SCHEMA_VERSION`; no open pull request takes 7.

```sql
CREATE TABLE note_devices (folder TEXT PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE device_notes (
  id TEXT PRIMARY KEY, folder TEXT NOT NULL, rev INTEGER NOT NULL,
  state TEXT NOT NULL,              -- 'shown', 'removed' (there) or 'hidden' (here); only 'shown' keeps its text
  text TEXT NOT NULL, created_at TEXT NOT NULL, utc_offset_minutes INTEGER,
  started_at TEXT, stopped_at TEXT, word_count INTEGER NOT NULL, character_count INTEGER NOT NULL,
  analysis TEXT, origin TEXT, saved_by TEXT
);
CREATE INDEX device_notes_created_at ON device_notes (created_at) WHERE state = 'shown';
CREATE TABLE sent_notes (
  id TEXT PRIMARY KEY, path TEXT,   -- its file in this device's folder; NULL when another folder holds it
  rev INTEGER NOT NULL,             -- 0 for a deleted note that no folder is known to have
  hash TEXT NOT NULL, removed INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL, utc_offset_minutes INTEGER   -- as first written, never changed again
);
CREATE TABLE note_files (path TEXT PRIMARY KEY, sha TEXT NOT NULL);   -- of the repository connected now
CREATE VIEW all_entries AS
  SELECT id, text, created_at, duration_ms, word_count, character_count, model_id, language, output_mode,
         paste_method, transcription_latency_ms, audio_path, COALESCE(is_note, 0) AS is_note, analysis,
         analysis_model, analysis_created_at, started_at, stopped_at, utc_offset_minutes, origin, saved_by,
         CAST(NULL AS TEXT) AS device
  FROM transcripts
  UNION ALL
  SELECT n.id, n.text, n.created_at, CAST(NULL AS INTEGER), n.word_count, n.character_count,
         CAST(NULL AS TEXT), CAST(NULL AS TEXT),
         CAST(NULL AS TEXT), CAST(NULL AS TEXT), CAST(NULL AS INTEGER), CAST(NULL AS TEXT),
         1, n.analysis, CAST(NULL AS TEXT), CAST(NULL AS TEXT),
         n.started_at, n.stopped_at, n.utc_offset_minutes,
         CAST(CASE WHEN n.origin IN ('spoken', 'assistant') THEN n.origin ELSE 'combined' END AS TEXT),
         n.saved_by,
         CAST(COALESCE((SELECT name FROM note_devices WHERE folder = n.folder), 'Another device')
              AS TEXT)
  FROM device_notes AS n
  WHERE n.state = 'shown' AND NOT EXISTS (SELECT 1 FROM transcripts AS t WHERE t.id = n.id);
```

The view is written so that SQLite reads the newest page from the two indexes: with a join, or with columns of different types in its halves, it would read and sort every entry first.
The view gives `combined` for an imported note whose `from` is missing or unknown, because an assistant's Today only limit leaves out what is `combined`.
The table keeps what the file said, so a page that wants to tell the two apart can.

The repository's `id`, the last commit seen and the "Keep notes for" of the last round are three keys in `settings`.
When "Keep notes for" got longer, the other devices' files are read again, for the notes that were too old before.
A copied data folder can leave an id in both tables: it is then shown from `transcripts`, and deleting, clearing and age limits act on both.

**Why not a column in `transcripts`.**
Dozens of queries read or change that table, and older versions open a newer database and carry on (`db.rs`, the check of `SCHEMA_VERSION`).
An older Scribe would upload the phone's notes as its own (`notes_for_backup` takes every note), and an age limit would delete them.
With a separate table, code that doesn't know about them misses them, which is the harmless mistake.

| Place | Imported notes |
| --- | --- |
| History, Notes tab | Shown among the others by time, "Note \| From Phone \| 12 words". Search, dates and sorting include them. A new `Database::search_entries` reads the view; `search_transcripts` stays as it is, so the Tauri app changes nothing |
| Actions on them | Copy, insert, open in an editor, combine, and "Remove from this PC". No edit, word fix, summary or sound |
| "Remove from this PC", "Clear all notes" | Sets `hidden` and drops the text, here only. It doesn't come back |
| "Clear all" on Dictations | Touches none |
| "Keep notes for" | Applies to them on this PC too: past the limit they become `hidden`, and older ones are not brought in |
| Statistics on Home | Left out, because these words were not spoken here |
| Export | Markdown and CSV include them, CSV with a last column `device`. JSON leaves them out: it is made for restoring, and a restore would turn them into this PC's own notes |
| "Restore" from JSON | Unchanged |
| Backup, `notes_for_backup` | Never sees them |

**Assistants** ([`ASSISTANT-ACCESS.md`](ASSISTANT-ACCESS.md)).

- `Access::search` and `Access::entry` read `all_entries` with the same `Access::readable`. So the Notes level covers imported notes: Off gives none, Today only gives those with a `created_at` in this PC's day, Everything gives all.
- The limit stays in the SQL `WHERE`, so its rule holds: two databases that differ only in older rows give byte-identical answers. The test for it gets older, hidden and removed imported notes.
- A note made yesterday on the phone that arrives today is yesterday's, and Today only can't read it.
- An entry gets one more field, `device`, `null` for this PC. No tool lists the devices.
- `combined` travels in `from`, so an entry joined on another device stays left out at Today only.
- `Access::stats`, suggestions and their replay keep reading `transcripts`.
- A note an assistant saves is held for 10 minutes as today, then goes out with `from` and `saved_by`. The other devices label it too.

## 6. Safety

**Text from the repository is untrusted.** Anyone who can write to it can put anything there.

- **Size:** a file up to 10 MB, a note up to 5 MB (as `import.rs` allows), a name up to 40 characters, 50 devices, 100,000 imported notes. The writer keeps the same limits, and names a note or file it can't send.
  What is over the last two limits is not brought in, but a `removed` line always counts, so the ids of deleted notes have no limit.
- **Paths:** only `notes/<letters>-<8 characters>/README.md` and `.../YYYY-MM/YYYY-MM-DD.md` with a real date are looked at. Nothing from the repository becomes a file name on the PC, except the id of a note opened in an editor (`DataDirs::editor_copy`), which must pass `valid_transcript_id`.
- **Broken files:** a note whose line can't be read is skipped and counted, and the others in the file are kept. No error text or log line holds words from a note or the repository's name.
- **Markdown and HTML:** History shows plain text, so links, images and HTML do nothing. A device's name is plain text too, on one line.
- **Values:** every value goes into SQL as a parameter. Word counts are counted here, never taken from the file.
- **Instructions in a note:** what an assistant reads may come from the repository, so section 4 of [`ASSISTANT-ACCESS.md`](ASSISTANT-ACCESS.md) applies to it as well.
- **Your own notes are out of reach:** even a hostile file can't change or delete a row in `transcripts`.

**What leaves the PC:** the note's words, summary, times and id, the name of an assistant that saved it, and the device name the user sees.
Never sound, the computer's name, the model or the language.
Dictations go only with "Back up all transcripts", as today, and are never brought in anywhere.
All-day listening never goes there.
The text is not encrypted by Scribe: GitHub, and whoever has access to the repository, can read it.

**The repository is made public.**
Every round asks before it reads or writes, and a repository that isn't private stops both directions.
Notes on the devices stay. The page says it in red.
Scribe can't close it again: its app has no permission to change a repository's settings.
What is in it, older versions included, has been readable for everyone since that moment [16].

**The phone's sign-in.**
The same GitHub App and the same device flow as the PC.

- **Permissions:** Contents, read and write, and Metadata, read. Every request in this design needs only these [8].
- **Which repositories:** at installation the user picks "Only select repositories" [9], and a token reaches only what both the user and the app can reach [10].
- **One repository:** the token request takes a `repository_id` that narrows the token to a single repository, also in the device flow [10]. If the app is installed on one repository, the first sign-in is already that narrow. If on several, the user picks the notes repository, and the phone signs in once more with its number.
- **Life:** an access token lives 8 hours and its refresh token 6 months; each refresh replaces both, and needs no client secret for a device-flow token [11]. A phone unused for 6 months signs in again. The tokens go into Android's Keystore-backed storage.
- **A lost phone:** the user revokes the app on GitHub, which ends all its tokens [12]. The PC then has to connect again too.

**Ruled out:** the web sign-in with PKCE, because GitHub still requires the client secret there [10] and an app can't keep one secret, though GitHub prefers it to the device flow for its better protection from phishing [13].
A personal access token typed by hand is more work and easier to give too much access.
An OAuth app asks for `repo`, which is every private repository.

## 7. What the user sees

**GitHub backup page.** One card, "Your other devices", under "What to back up", shown when connected:

```text
Your other devices
  Share notes between devices                                      [ off ]
  Shows notes from your phone and other PCs in History, and yours there.
  This PC's name                                                   [ PC       ]
  Your other devices show it beside this PC's notes.
```

| Where | Text |
| --- | --- |
| Switch, "Back up notes" is off | "Turn on Back up notes first." |
| "More" beside the switch | "This PC writes its notes to its own folder, notes/pc-k3v7x2qa. Files from earlier backups stay as they are. A deleted note goes from every device, but its words stay in the repository's history on GitHub." |
| Backup status, a fourth line "Other devices" | "Checked Dec 28, 2026, 2:38 PM", or "Nothing from another device yet" |
| "Sync now" with news | "Backed up 2 items into 1 file. 3 notes came in." |
| Public repository | "Your notes repository is not private, so others may read what is in it. Scribe has stopped sending and bringing in notes. Make it private on GitHub." |
| A newer format | "Some notes were written by a newer Scribe. Update Scribe to see them." |
| A broken file | "One file from Phone could not be read. Its notes on this PC are kept." |
| A copied or restored data folder | "This looks like a copy of another PC's Scribe, so it now shares notes as PC 2." |

**History**

| Where | Text |
| --- | --- |
| An imported note's line | "Note \| From Phone \| 12 words" |
| Its menu | "Remove from this PC" |
| The question | "Remove this note from this PC?" "It stays on Phone and in your notes repository, and won't come back here." "Remove" |
| Deleting an own note, when sharing is on | Today's text, and "Your other devices remove it too." |
| "Clear all notes?", when sharing is on | "This permanently deletes every saved note (and its audio clip) on this PC. Your notes repository and your other devices keep their copies. This can't be undone." |
| Your data, export as JSON | "JSON leaves out notes from your other devices." |

**Who does nothing notices nothing.**
The switch is a new setting, `githubSyncDevices`, off by default and off after a disconnect.
With "Back up notes" already on, the files, times and requests stay exactly today's until the switch is turned on.
Then the first round copies this PC's notes into its folder and brings in the others'.
An older Scribe doesn't know the setting: going back means today's files again.

## 8. Pull requests

| # | Pull request | Files | Needs | May not touch |
| --- | --- | --- | --- | --- |
| 1 | `fix(core)`: a deleted or corrected entry leaves the backup at once, also after a change of time zone or while disconnected | `data_hygiene.rs`, `assistants/suggestions.rs` and their callers in both apps, `db.rs`: `leaves_github_too`, `github_backup.rs`: `removal_of`, `day_file.rs` | 396 | Migrations, the files' format |
| 2 | The file format | `scribe-core/src/note_file.rs`, `scribe-core/tests/note-files/` | - | Everything else |
| 3 | GitHub: the two cheap questions, a commit's listing, reading by `sha`, three tries, one write a second | `github_backup.rs`, `github_backup/fake_github.rs` | 1 | `day_file.rs`, database |
| 4 | Database version 7 | `migrations/007_device_notes.sql`, `db.rs`, `scribe-core/src/device_notes/store.rs` | 2 | `native/`, `note_sync.rs` |
| 5 | Sending | `device_notes/send.rs`, `settings.rs` and `github_oauth.rs` (the setting), `note_sync.rs` | 1, 3, 4 | `db.rs`, `native/` |
| 6 | Bringing in, and the 5-minute round | `device_notes/bring_in.rs`, `note_sync.rs`, `events.rs` | 5 | `db.rs`, `native/` |
| 7 | Reading: History's search, export, assistants | `device_notes/read.rs`, `export.rs`, `assistants/{store,tools}.rs`, `ASSISTANT-ACCESS.md` | 4 | `note_sync.rs`, `native/` |
| 8 | History and Your data | The two pages' own files, `docs/PARITY.md` | 7, 396 | Kit, `crates/` |
| 9 | GitHub backup page: the card. This makes it available | The page's own files, `docs/PARITY.md`, `README.md` | 6, 8 | Kit, `crates/` |
| 10 | Android app: files, sign-in and list of notes | Its own project, with a design of its own | 2, and 9 tried by the owner | Everything else |

Side by side: 1 with 2; then 3 with 4; then 5 with 7; then 6 with 8.
Only 4 changes the database.
At most two wait for review at once.
Until 9, only tests turn the setting on, so 5 to 8 can be released without anybody noticing.

```rust
// scribe_core::note_file (2): no clock, no database, no network
pub struct NoteEntry { pub id: String, pub made: DateTime<Utc>, pub offset: Option<i32>, pub rev: u32, /* section 2 */ }
pub struct DayNotes { pub notes: Vec<NoteEntry>, pub removed: Vec<String>, pub unread: u32 }
pub fn render(day: NaiveDate, notes: &DayNotes) -> String;
pub fn parse(text: &str) -> Result<DayNotes, Unreadable>;      // Unreadable::{Newer, Broken}
pub fn path_of(folder: &str, note: &NoteEntry) -> String;
// scribe_core::device_notes::store (4), on Database; in the order of a round
pub fn begin_note_round(&mut self, repository: u64) -> Result<(), CommandError>;   // another one: every sha is dropped
pub fn seen_note_commit(&self) -> Result<Option<String>, CommandError>;            // and note_commit_was_seen
pub fn forget_other_note_files(&mut self, listed: &HashSet<String>) -> Result<(), CommandError>;
pub fn note_files(&self) -> Result<HashMap<String, String>, CommandError>;         // the kept shas; keep_note_file adds one
pub fn bring_in_device_name(&mut self, file: &FileHere, name: &str) -> Result<(), CommandError>;
pub fn bring_in(&mut self, file: &FileHere, notes: &DayNotes) -> Result<BroughtIn, CommandError>;  // one transaction
pub fn notes_to_send(&mut self, now: DateTime<Utc>) -> Result<NotesToSend, CommandError>;        // saves each new rev first
pub fn note_day_was_sent(&mut self, day: &DayToSend, sha: &str) -> Result<(), CommandError>;
pub fn hide_device_note(&self, id: &str) -> Result<(), CommandError>;
pub fn note_device(&self) -> Result<Option<NoteDevice>, CommandError>;             // and ensure_note_device, rename_note_device
pub struct NotesToSend { pub days: Vec<DayToSend>, pub unsent: Vec<UnsentNote> }   // unsent: named, with why
impl DayToSend { pub fn over(&self, there: &DayNotes) -> DayNotes }                // what to write in place of the file there
// scribe_core::device_notes::read (7)
pub struct ShownEntry { pub entry: Transcript, pub device: Option<String> }
pub fn search_entries(&self, query: &EntrySearch) -> Result<EntryPage, CommandError>;
// CoreEvent (6): DeviceNotesChanged, for History to read its list again
```

**Tests, by pull request**

- **1:** a deletion and a word fix are in the fake repository without another dictation. A deletion after a change of time zone, over midnight too, and one made while disconnected both leave the file. Another entry with the same words on a neighboring day stays.
- **2:** render then parse gives the same for random texts, and for texts made of the format's own lines, `-->`, backslashes, every line end and other scripts. Pairs of a file and its JSON in `tests/note-files/`, which the Android app must pass unchanged. A cut-off file at every byte never panics and never gives a `removed` line that wasn't there.
- **3:** the fake GitHub learns `ETag`, 304, commits, a public repository, another `id`, and a 409 because of another file.
- **4:** migration from every earlier shape; a version 6 build opens a version 7 file, and its backup, age limit and statistics don't see imported notes.
- **5 and 6:** two and three databases against one fake repository, one test for each row of the tables in sections 3 and 4. A crash at every step, by stopping after each request and each transaction, always ends the same as without it. Notes made on both while offline appear on both, once each. A deleted note stays gone after a restart, an old file, a restored copy and a reconnect. With the setting off, the requests are exactly today's.
- **7:** the byte-identical test of Today only, with imported notes; statistics unchanged; a JSON export restored elsewhere holds only own notes.
- **8 and 9:** model tests, golden pictures at 100, 125 and 150 percent, and the pages' proof scripts, with one, many and long device names.

**Only provable for real**

- Two PCs, or two test copies with their own data folders, and one private test repository. Never somebody's own notes.
- The points under "Not confirmed" below.
- How the day files look on GitHub's site and in its phone app.

## 9. Questions for the owner

The build goes ahead with these defaults.

1. **Should "Clear all notes" and "Keep notes for" also delete on the other devices?** Default: no, only on this PC, as the backup works today. One click should not empty the phone.
2. **Should the old day files be cleaned up?** Default: leave them. The old notes are then on GitHub twice, in the old files and in the PC's folder. They can be deleted there by hand once all PCs share notes; Scribe doesn't write them again.
3. **One GitHub App for PC and phone, or two?** Default: one, so there is one thing to install. With two, a lost phone could be cut off without the PC having to connect again.
4. **Should somebody who connects GitHub for the first time get the switch on?** Default: off for everybody in the first release, then on for new connections once it has proved itself.

**Defaults that are easy to change later:** 5 minutes between rounds; "PC" and "Phone" as first names; a lost phone's notes stay in History and can only be removed from this PC, not edited.

## Sources, read on December 28, 2026

1. [Basic writing and formatting syntax](https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax): hiding content with comments, ignoring Markdown
2. [REST API endpoints for commits](https://docs.github.com/en/rest/commits/commits?apiVersion=2022-11-28): the commit's id as the `ETag`
3. [Best practices for using the REST API](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api): conditional requests, a second between writes
4. [Rate limits for the REST API](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)
5. [REST API endpoints for Git trees](https://docs.github.com/en/rest/git/trees?apiVersion=2022-11-28)
6. [Using the REST API to interact with your Git database](https://docs.github.com/en/rest/guides/using-the-rest-api-to-interact-with-your-git-database): 409 for an empty repository
7. [Removing sensitive data from a repository](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/removing-sensitive-data-from-a-repository)
8. [Permissions required for GitHub Apps](https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps?apiVersion=2022-11-28)
9. [Installing your own GitHub App](https://docs.github.com/en/apps/using-github-apps/installing-your-own-github-app)
10. [Generating a user access token for a GitHub App](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app): device flow, `repository_id`, the client secret of the web sign-in
11. [Refreshing user access tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens)
12. [Token expiration and revocation](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/token-expiration-and-revocation)
13. [Best practices for creating a GitHub App](https://docs.github.com/en/apps/creating-github-apps/about-creating-github-apps/best-practices-for-creating-a-github-app)
14. [REST API endpoints for Git blobs](https://docs.github.com/en/rest/git/blobs?apiVersion=2022-11-28): up to 100 MB
15. [REST API endpoints for repository contents](https://docs.github.com/en/rest/repos/contents?apiVersion=2022-11-28): sizes, requests at the same time
16. [Setting repository visibility](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/managing-repository-settings/setting-repository-visibility)

**Tried on a public repository:** the newest commit's `ETag` is its id, and asking again with it gave 304 without raising the count of used requests.

**Not confirmed**

- Whether a token narrowed with `repository_id` stays narrow after a refresh. GitHub's pages don't say. Pull request 10 must test it; the installation's own choice of repositories limits the token either way.
- Whether GitHub's limit of ten tokens for each user, app and scope [12] counts for GitHub Apps. It would matter only with many devices.
- That `commits/HEAD` stays: GitHub's page [2] names a commit's `sha`, a branch and a tag, not `HEAD`. It worked when it was tried.
- What GitHub answers to a write with the `sha` of a file that was deleted meanwhile. The page [15] doesn't say; a 409 is expected.
- Whether two devices writing different files at the same moment get a 409. GitHub's page warns about parallel requests [15] without naming this case, so the design expects it.
- The permissions and the kind of Scribe's own GitHub App. The code's comments say Contents without administration; its settings on GitHub were not looked at.
- Android's storage for the tokens and how often a phone may run a round in the background. That belongs to the Android design.
