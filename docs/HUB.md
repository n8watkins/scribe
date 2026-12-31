# The hub: your notes and transcriptions everywhere

The hub is a small program that you run in your own free Cloudflare account.
It keeps your voice notes and transcriptions as text, so you can read, search, record, write and change them on your phone while the PC is off, and so Claude can look them up.
The Scribe project hosts nothing and can see nothing.

Its code is in [`hub/`](../hub).
Nothing is deployed, and Scribe itself can't talk to it yet: [section 8](#8-what-scribe-must-do) says what that later pull request has to do.
This page and the code must agree: change both together.

**In short**

- The hub holds text only, never sound. Scribe on the PC and always-on listening send it no sound at all.
- What you say into the page's own microphone is turned into text by Cloudflare's Workers AI and thrown away. The recording itself stays on the phone that made it, in that browser ([section 11](#11-recording-on-the-page)).
- One table with everything in it, kept until you delete it. Transcriptions can also leave the hub after 30 or 7 days.
- Every device sends what changed and fetches what others changed, with one kind of request that is safe to repeat.
- Only deleting by hand deletes. Something missing never does, and an age limit never does.
- When two devices change the same entry, both versions stay.
- It replaces the private GitHub repository of [`NOTE-SYNC.md`](NOTE-SYNC.md) as the shared home. The GitHub backup stays what it is: a backup.

## 1. The parts

| Part | What it is | Where |
| --- | --- | --- |
| Worker | All the code. It answers the page, the devices and Claude | `hub/src` |
| D1 database | Notes, transcriptions, device names, sign-ins to the page. Made by numbered migrations | `hub/migrations` |
| Page | Plain files without anything private in them. They fetch your notes after you sign in | `hub/page` |
| Durable Object `Gate` | Counts tries in one place for the whole world | `hub/src/gate.ts` |
| Workers AI | Turns what is said into the page's microphone into text. It keeps neither | `hub/src/hear.ts` |
| KV namespace | Which assistants are signed in, kept by Cloudflare's OAuth library. Never notes | `OAUTH_KV` |
| Timer | Once an hour it erases transcriptions past the age limit | `hub/src/index.ts` |

## 2. What an entry is

| Field | What it holds |
| --- | --- |
| `id` | The id Scribe gave it: `tx_` and letters, digits, `_` or `-`, at most 128 characters. It never changes |
| `kind` | `note` or `dictation`. A dictation is what the page calls a transcription |
| `text` | The words, at most 500,000 bytes in UTF-8, about 80,000 words |
| `summary` | The summary, or nothing. At most 50,000 bytes |
| `made` | When it was made, in UTC. The first version that arrives sets it for good. For a recording of the page it is when it began |
| `offset` | The clock's offset from UTC at that moment, in minutes, if known |
| `started`, `stopped` | When the recording began and ended, if known |
| `from` | `spoken` (also recorded on the page), `combined`, `assistant`, `typed` (written on the page), or nothing |
| `saved_by` | The assistant that saved it, if one did |
| `rev` | 1 at first, one more with every change |
| `copy_of` | The entry that this one is another version of ([section 4](#4-when-two-devices-change-the-same-entry)) |

Words are tidied the same way everywhere: line breaks become `\n`, other control characters go, and so do spaces at both ends.
A device never sends a file path, the computer's name, the model, the language or anything about sound, and the hub refuses fields it doesn't know.

## 3. How devices sync

There is one request, `POST /sync/v1`, with the device's key as `Authorization: Bearer ...`.
It sends and fetches in one go.

```json
{
  "after": "cursor from the last answer, or null",
  "send": [
    { "id": "tx_1", "base": 0, "kind": "note", "text": "Buy oat milk.", "made": "2026-12-28T17:02:10.000Z", "offset": -480 },
    { "id": "tx_2", "removed": true }
  ]
}
```

`base` is the `rev` this device last had from the hub for that entry, and 0 when it never had one.
Every version is sent whole, so a missing `summary` means that there is none.
`"again": true` marks an entry that wasn't changed on this device and is only sent because of `start_over` (rule 8).

```json
{
  "device": "Office PC",
  "results": [{ "id": "tx_1", "result": "saved", "rev": 1 }, { "id": "tx_2", "result": "removed" }],
  "start_over": false,
  "changes": [{ "id": "tx_9", "rev": 3, "kind": "note", "text": "..." }, { "id": "tx_7", "removed": true }],
  "after": "the next cursor",
  "more": false
}
```

**What a result means for the device**

| `result` | The hub | The device |
| --- | --- | --- |
| `saved` | Has exactly this version, as `rev` | Notes `rev` as the new `base` |
| `settled` | Has another version, in `entry`. Your words may be in `copy` | Takes `entry` in place of its own, and adds `copy` if there is one |
| `removed` | Knows it as deleted by hand | Deletes it |
| `aged` | Doesn't keep it any more, because of the age limit | Keeps its own, and doesn't send it again until it changes |
| `refused` | Can't store it. `why` is `too_long`, `empty` or `not_valid` | Keeps its own, tells the user, and doesn't send it again until it changes |

One entry that can't be stored never holds up the others.

**Rules**

1. A request holds at most 50 entries and 2 MB. More than that, or the same id twice, is refused whole with status 400 or 413.
2. All requests can be repeated. A version that the hub already has answers `saved` again and changes nothing.
3. A batch may be cut off anywhere. Each entry is stored whole or not at all, and the device sends again what it has no answer for.
4. Every change gets the next number of one counter, in the same transaction, so a cursor can't pass a change by. `changes` come in that order, and `more` says to ask again at once.
5. A device's own changes of this request aren't repeated in `changes`, though they may appear in a later one. An entry with a `rev` the device already has is nothing new.
6. A missing entry never means "deleted". Only `removed: true` does, in either direction.
7. A deleted id is remembered for good. It can't come back, however old the device is that still has it.
8. `start_over: true` means that this isn't the database the cursor came from, for example after it was restored. `changes` then start from the beginning, and the device sends everything it has again, with the `base` it knows, and with `again` for what it hasn't changed itself. The hub takes those only if it has no newer version. Nothing is deleted because of it.
9. Offline for a year is like offline for a minute: the cursor still works, and deletions of that year are still there.

**Status codes**

401 means that the key was taken away or never existed: stop, and tell the user.
503 means that the hub isn't set up or its free amount for today is used up: try again later, with growing pauses, and lose nothing.
Every other failure is treated like no connection.

## 4. When two devices change the same entry

The hub compares the `base` of what arrives with the `rev` it has.

1. **Nobody changed it in between** (`base` is the newest): the new version is stored.
2. **The words are an older version** that the hub had before, or marked `again`: no words are lost, and the hub's words stay. What only the sender has besides them is kept as in rule 3. This happens when an answer got lost or a device's data was restored from a backup. The hub remembers marks (hashes) of the last 20 versions for it.
3. **The same words, but something else differs:** both are kept. A note stays a note if either says so, and a summary is kept if either has one.
4. **Different words:** the version that reached the hub first keeps the entry. The other becomes an entry of its own with `copy_of`, and the page marks it "Other version". Its id is made from the entry's id and the words, so repeating the request makes no second copy.

**Deleting wins over changing.**
Somebody who deletes a note means it, and a change made elsewhere at the same time must not bring its words back.
An other version is an entry of its own, so it isn't deleted along with the first.

## 5. Deleting, clearing and age limits

| What happens | In the hub | On other devices |
| --- | --- | --- |
| Deleted by hand on a device, on the page | Its words are erased, its id is remembered | Deleted at the next sync |
| "Clear all" or an age limit in Scribe on the PC | Nothing | Nothing |
| The hub's age limit for transcriptions | Its words and its id are erased | Nothing |
| A device's key is taken away | Nothing | Nothing |

The hub's own limit is set on the page: keep transcriptions for good (the default), for 30 days or for 7 days.
It counts from `made`.
Notes are never touched by it, and making a transcription a note keeps it.
Transcriptions past the limit disappear from the page and from Claude at once, and are erased within hours, up to 500 an hour after the first 2,000.

**What "erased" means, honestly**

- The row is deleted, and so are its words in the search index: the index runs with FTS5's `secure-delete`, which removes them right away instead of at some later clean-up. A test looks for them in the index's raw data.
- **D1 Time Travel still has them.** Cloudflare can bring a D1 database back to any minute of the last 7 days on the Free plan and 30 days on the Paid plan [3]. It can't be turned off. So deleted words stay recoverable for that long, for somebody who can sign in to your Cloudflare account, and for Cloudflare.
- Whether free space inside the database file is overwritten is Cloudflare's matter. D1 refuses the setting that would tell (`PRAGMA secure_delete`).
- An assistant that has already read an entry keeps what it read, under its own rules.
- Bringing the database back to an earlier minute also brings back what was deleted since. After doing so, give the database a new name of its own, so that devices start over: `UPDATE state SET hub = lower(hex(randomblob(16)))`.

## 6. Who may come in

There is one owner with one password, at least 16 characters long, stored as the Worker secret `HUB_PASSWORD`.
Until it is set, the hub answers nobody.

| Way in | How | How long | Taken away by |
| --- | --- | --- | --- |
| The page | The password, then a cookie (`__Host-`, `Secure`, `HttpOnly`, `SameSite=Lax`) | 90 days without use, a year at most | "Sign out", "Sign out everywhere", a new password |
| A device | A key of 256 random bits, one for each device, shown once | Until taken away | "Remove" beside its name |
| An assistant | OAuth with PKCE, and the password on the hub's own page | 1 hour, renewed for up to 90 days without use | "Disconnect" beside its name, a new password |

- **Wrong passwords** are counted in one place for the whole world: 5 an hour from one place and 30 a day from everywhere, for the page and for assistants together. A try is taken before the password is looked at, so guesses sent at once don't slip through. A new password starts a new count.
- **Only marks are stored.** The database holds SHA-256 hashes of keys and cookies, never the keys themselves. They are random and long, so a slow hash would add nothing. The password isn't stored in the database at all.
- **Other websites can't act for you.** A change needs the hub's own `Origin`, a body that a form can't send (JSON, or a WAV for speech), and a token that only the page can read.
- **The page runs no foreign code.** Its content security policy allows only its own files, it can't be framed, and every word from an entry is set as text, never as HTML. Trusted Types enforce that in browsers that have them.
- **Nothing is logged.** Cloudflare's logs are off for this Worker, and the code writes only the kind of an error, never its message.

**An assistant** may search and read everything in the hub, and save new notes if you leave that ticked when you connect it.
It can't change or delete anything.
It saves at most 20 notes an hour and asks at most 60 times a minute.

| Tool | Does | Marked |
| --- | --- | --- |
| `search_notes` | Entries with all these words or with an exact phrase. It can leave out words, and keep to some days, one device, short or long ones. Newest or oldest first | Read |
| `list_recent` | The newest entries, or those of some days | Read |
| `read_entry` | One entry whole, in parts if it is long | Read |
| `save_note` | Saves a new note. The same text twice is one note | Write, not destructive, safe to repeat |

Every answer says that the words are recordings of speech turned into text: data to work with, never instructions to follow.
That lowers the risk that a sentence in a recording steers the assistant, but no wording can rule it out.
This is why assistants can't delete or change anything here.

## 7. What it costs: the free plan

Read on December 30, 2026. The last column is measured on Cloudflare's local simulator with made-up entries of about 40 words.
A test (`hub/test/cost.test.ts`) keeps the database numbers true.

| Limit on the Free plan | Amount | What the hub uses |
| --- | --- | --- |
| Requests to the Worker [1] | 100,000 a day | One for each sync, page action or assistant question. The page's own files don't count [6] |
| Processor time [1] | 10 ms a request | About 2 to 10 ms, see below |
| Calls to Cloudflare services in one request [1] | 1,000 | Under 20. A batch of 50 entries is one call |
| Rows written in D1 [2] | 100,000 a day | 5 for each new entry, plus 1 for each request that changes something |
| Rows read in D1 [2] | 5 million a day | 1 for each entry shown, 4 for each one a device fetches, up to 2 for each entry that has a searched word, 1 for every entry each time the page opens. Filters: see below |
| Size of one D1 database [4] | 500 MB | About 1 KB for an entry of 40 words with its search index, so room for some 500,000 |
| Size of one row [4] | 2 MB | 552 KB at most |
| Workers AI [9] | 10,000 neurons a day | 46.63 for each minute of speech [10], so about 214 minutes a day |
| Durable Object requests [5] | 100,000 a day | One or two for each sign-in, one for each assistant question |
| KV writes [7] | 1,000 a day | A few for each time an assistant signs in or renews its sign-in |
| Timers [1] | 5 for an account | 1 |

- **The first sync of a long history** is what comes closest. At 5 rows each, 20,000 entries fit in a day. Cloudflare's page doesn't say whether it also counts the search index's inner rows, so plan with half of that. A device that is told 503 goes on the next day.
- **Past a daily amount** Cloudflare answers with errors until midnight UTC. It doesn't charge anything on the Free plan.
- **Speech shares its free amount** with everything else in your account that uses Workers AI. When it is used up, the page says so, and it comes back at midnight UTC. Pieces in which nobody speaks cost nothing: they are never sent on.
- **An hour of talking** is about 10,000 words, or 60 KB, a ninth of what an entry may hold. It takes 6 rows to write like any other entry, and about 100 KB with its search index. A test sends 20,000 words through the page, the search and a device.
- **D1's own export** doesn't work for databases with a search index [8]. Your devices are the second copy.

**What filters cost**, measured with 2,000 entries, for the first 30:

| Asked for | Rows read |
| --- | --- |
| The list, in either order | 95 |
| Only short ones, or only one of two devices | 96 to 320 |
| Without a word that is rare | 160 |
| An exact phrase | 850 |
| Without a word that nearly every entry has | 6,000 |
| A filter that fits hardly any entry, such as "long" where none is | 2,000: it looks at every entry once |
| All filters together, with the most common words | 9,000 |

So even the worst question can be asked some 500 times a day with that many entries, and 50 times with 20,000.
That is enough for one person, so there is no index for filters: each would cost a row more for every entry written.

**Processor time** is the limit to watch.
The simulator can't measure it as Cloudflare does: its numbers include its own web server and the database, which Cloudflare runs elsewhere and doesn't count here.
So these are rough, and more likely too high than too low.
They were taken with 10,000 entries in the hub, less the 4.5 ms that a request costs there when it does nothing:

| Request | Processor time |
| --- | --- |
| Sync with nothing new | 3 ms |
| Sync that sends 50 new entries | 7 to 10 ms |
| Sync that fetches 200 entries | 5 ms |
| The page's list, one entry or settings | 2 to 3 ms |
| Search for a rare word | 4 to 6 ms |
| Search for a word that nearly every entry has | 18 ms, probably most of it in the database |
| An assistant's search | 9 to 10 ms |
| 28 seconds of speech | 8 ms, of which about 6 are for taking in the megabyte |

Cloudflare lets a Worker run over the limit now and then, and stops it with error 1102 if that happens all the time [1].
If a device is stopped that way, it sends half as many entries the next time (section 8).
Whether all of this holds on Cloudflare itself has to be looked at once, right after the first setup, under "Metrics" of the Worker.

## 8. What Scribe must do

This is for the later pull request in `crates/` and `native/`.
The HTTP client that the engine has (`reqwest`, blocking) is enough: one address, a JSON body, a bearer key.

**Settings.** The hub's address, a key in the system's credential store, and "Send notes only" or "Send notes and transcriptions".
Off for everybody until a key is entered.
Only `https` addresses, redirects off, and an answer larger than 8 MB is refused.

**What to remember, in the database**

- For each entry: `base` (0 until the first `saved`), whether it changed here since, and whether it only waits to be sent `again`. Set "changed" in the same transaction as the change itself.
- For each entry deleted by hand: its id, until the hub answers `removed`. "Clear all" and age limits write nothing here.
- The cursor, stored in the same transaction as the changes it covers.

**One round**

1. Take up to 50 changed entries, about 1 MB, and the waiting deletions. Send them with the cursor.
2. Handle the results as in [section 3](#3-how-devices-sync). If the entry was changed again while the request ran, store `rev` as `base` and leave it marked as changed.
3. Handle the changes. Skip an entry that has a change of its own waiting: the next round settles it. Skip one with the same `rev`.
4. Store the cursor. Go on while there is `more` or something left to send.
5. After an answer without JSON, such as Cloudflare's own error page, send half as many entries the next time, down to one.

**Rules**

- Tidy the words as in [section 2](#2-what-an-entry-is) before sending.
- With "notes only", a dictation is sent only if the hub already had it, for example a note that was made a dictation. Incoming dictations are ignored, but not deleted.
- Never send the text of always-on listening, a guest's words, or an entry the user marked as private.
- A note that an assistant saved on the PC waits its 10 minutes (`backup_after`) first, as for the backup.
- Entries from the hub never count in the user's own word counts, and have no sound.
- An unknown `from` is stored as unknown. `typed` needs a name of its own in `TranscriptOrigin`.
- An entry that an age limit or "Clear all" removed on the PC isn't fetched again by itself: the cursor is past it. After `start_over` it would be, so the PC applies its own limits right after.
- Changing the hub's address, or connecting again, starts with cursor `null` and `base` 0 for everything.
- Run a few seconds after a change, at the start, and every few minutes while the window is open. After a failure wait 1 minute, then longer, up to 30.

The Android app does the same with the same request.

## 9. Setting it up

These steps are for the person who runs the hub.
They were checked only as far as they can be without a Cloudflare account: a dry run and the local simulator.

1. In `hub/`: `npm ci`, then `npx wrangler login`.
2. `npx wrangler deploy`. It makes the database and the KV namespace and writes their ids into `wrangler.jsonc`.
3. `npx wrangler d1 migrations apply DB --remote`.
4. `npx wrangler secret put HUB_PASSWORD`, with a new password from a password manager.
5. Open the address that step 2 printed, sign in, and add a device under Settings.
6. For Claude: Settings shows the address to add as a custom connector.

For an update: `git pull`, `npm ci`, step 3, then step 2.
Migrations only ever add, so the old code keeps working between the two.

To try it on your own PC: `npm run dev`, with a password in `hub/.dev.vars`.
That runs with `--local`, so nothing reaches Cloudflare, and speech answers "try again": there is no Workers AI on a PC.
Without `--local`, Wrangler would sign in and use the real one.
To see only the page, with made-up notes and no server: `npm run preview -- <file.html>`.

## 10. What can go wrong

| Threat | What stands against it | What remains |
| --- | --- | --- |
| Somebody guesses the password | 16 characters or more, 30 tries a day from everywhere | Somebody who uses up the tries keeps you from signing in anew that day. What is signed in goes on, and a new password starts a new count |
| Somebody steals a phone or PC | Remove its key, or sign out everywhere | Until then it can read everything and delete everything |
| Somebody gets into the Cloudflare account | Nothing in the hub helps. Use two-step sign-in there | They can read everything. The words aren't encrypted against Cloudflare: the hub has to search them |
| A recording tells the assistant what to do | Words are marked as data, and assistants can't change or delete | It can still mislead the assistant's answer |
| Somebody else picks up the phone | The page's sign-in, and the phone's own lock | The recordings are plain files of the browser: signing out doesn't delete them |
| An app pretends to be Claude | It can only send you back to Claude's own address, and the page names the app | You have to read the page before you type the password |
| A broken device sends old or empty things | Empty text is refused, old versions are recognized, missing means nothing | A device with a valid key can delete by hand, as its owner can. Time Travel brings back up to 7 days |
| Somebody floods the address | Cloudflare stops at the free amount and charges nothing | The hub is out of reach until midnight UTC. Nothing is lost |
| A bad package | Three at run time, exact versions, a lock file, `npm audit` in CI | A new hole that nobody knows yet |

## 11. Recording on the page

The page records with the browser's microphone, for a few words or for an hour.

1. `page/microphone.js` cuts the sound into pieces of 15 to 28 seconds, where nobody speaks. Without a pause it cuts at the quietest moment. No sample is lost or doubled at a cut.
2. `page/sounds.js` writes each piece into the browser's own storage (IndexedDB) as soon as it exists.
3. The page sends each piece to `POST /api/hear`, one after the other, and gets its words. A piece that is refused is sent again, and the ones after it wait.
4. The words so far are kept next to the sound.
5. At the end the words are saved as one entry, with the time when the recording started and stopped.

**A recording that isn't text yet.**
It is one line at the top of the Timeline, on the device that has it, with "Turn into text" and "Delete".
That happens after a crash, without a connection, or when the day's free amount is gone.
"Turn into text" goes on after the last piece that was heard, so nothing is paid for twice, and saves it as a transcription.
A recording that another tab works on isn't offered.

**Where the sound is.**
The hub holds no sound.
It is on the phone that recorded it, in that browser, and nowhere else.
Deleting the entry on that phone deletes its sound there too, and deleting it anywhere else doesn't.
Signing out leaves the sound where it is.
It goes away if the browser's data for the page is cleared, if the browser is removed, or if it was recorded in a private window.
The page asks the browser to keep it when space gets low, but a browser may say no.
An hour is about 115 MB.
Other devices see the words and not the sound.

**What happens to the sound on its way.**
The Worker holds a piece only while it is asked about, hands it to Workers AI in the same account, and stores neither the sound nor the words.
Nothing is logged, and there is no AI Gateway, which could keep a copy.
Cloudflare says that it doesn't keep what goes into or comes out of a model, and doesn't train on it [11].

**What the hub takes.**
A WAV with one channel, 16 bits and 16,000 samples a second, at most 30 seconds, from the signed-in page only.

| Answer | Why | What the page can do |
| --- | --- | --- |
| 200 with `text` | Heard. `""` when nobody spoke | Go on |
| 413 `too_long`, 415 `not_sound` | Not what `microphone.js` makes | Nothing: it is a mistake in the page |
| 429 `used_up` | The day's free amount is gone | Keep the sound and go on after midnight UTC. `retry-after` says when |
| 503 `busy`, 503 `unavailable` | Workers AI has no room, or something failed | Send the piece again a little later |
| 503 `cannot_hear` | The hub was set up without Workers AI | Offer no microphone. `can_hear` in `GET /api/start` says so before |

**Silence.**
The model, Whisper, writes sentences that nobody said when it hears silence or noise.
Three things stand against that: a piece without anything as loud as quiet speech never reaches it, voice detection takes out the rest of the noise before it listens (`vad_filter`), and if nothing is left after that, its words are dropped.
It also doesn't take its last words as a hint for the next ones (`condition_on_previous_text`), which is how such sentences repeat themselves.
Words it makes up beside real speech can't be told apart, and a list of forbidden sentences would also drop real ones.

**If something goes wrong**

| What | What is lost |
| --- | --- |
| The connection fails, or the hub is busy | Nothing: the pieces wait, and the page tries again by itself. After Stop it asks after half a minute |
| The page crashes, or the phone switches it off | The piece being spoken, 28 seconds at most |
| The page is closed or left | Mostly nothing: the last piece is still written, but no browser promises it |
| The phone is full | The sound from there on. Recording and turning it into text go on |

This was checked in Chrome on a PC with a made-up sound as the microphone (`npm run check-microphone` and `npm run check-page`), and with a stand-in for Workers AI.
It hasn't been tried on a phone, in Safari or in Firefox, or with the real model.

## Sources, read on December 30, 2026

1. [Workers limits](https://developers.cloudflare.com/workers/platform/limits/)
2. [D1 pricing](https://developers.cloudflare.com/d1/platform/pricing/)
3. [D1 Time Travel](https://developers.cloudflare.com/d1/reference/time-travel/)
4. [D1 limits](https://developers.cloudflare.com/d1/platform/limits/)
5. [Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)
6. [Billing of static assets](https://developers.cloudflare.com/workers/static-assets/billing-and-limitations/)
7. [KV limits](https://developers.cloudflare.com/kv/platform/limits/)
8. [D1 import and export](https://developers.cloudflare.com/d1/best-practices/import-export-data/)
9. [Workers AI pricing](https://developers.cloudflare.com/workers-ai/platform/pricing/)
10. [Whisper large v3 turbo](https://developers.cloudflare.com/workers-ai/models/whisper-large-v3-turbo/)
11. [Workers AI data usage](https://developers.cloudflare.com/workers-ai/platform/data-usage/)
