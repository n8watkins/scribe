-- Times are milliseconds since 1970 in UTC, with the PC's offset from UTC in
-- minutes beside them. No table here holds words that were said, except the
-- titles in `conversations` and the file names in `drafts`: the words are in
-- the weekly tables that src/words.rs makes and drops.

CREATE TABLE conversations (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  -- NULL while every phrase in it is being deleted.
  started_at INTEGER,
  ended_at INTEGER,
  utc_offset INTEGER NOT NULL,
  title TEXT,
  -- 'hand' or 'scribe'.
  title_by TEXT,
  -- Phrases that join it later are private too.
  private INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX conversations_started ON conversations (started_at);
CREATE INDEX conversations_ended ON conversations (ended_at);

CREATE TABLE segments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  uuid TEXT NOT NULL UNIQUE,
  source TEXT NOT NULL,
  started_at INTEGER NOT NULL,
  ended_at INTEGER NOT NULL,
  utc_offset INTEGER NOT NULL,
  state TEXT NOT NULL CHECK (
    state IN ('pending', 'held', 'done', 'no_text', 'filtered', 'covered', 'failed')
  ),
  -- What a held phrase was before, and what an edited one was.
  held_from TEXT,
  edited_from TEXT,
  edited INTEGER NOT NULL DEFAULT 0,
  private INTEGER NOT NULL DEFAULT 0,
  conversation_id INTEGER,
  -- 'split': a conversation begins here by hand. 'join': the pause before it
  -- was joined by hand.
  seam TEXT,
  audio_path TEXT,
  -- The span of the dictation a covered phrase belongs to.
  dictation INTEGER,
  -- Whether it ever had words in a weekly table.
  worded INTEGER NOT NULL DEFAULT 0,
  -- The deletion that hides it from every read.
  deletion_id INTEGER
);

CREATE INDEX segments_started ON segments (started_at);
CREATE INDEX segments_conversation ON segments (conversation_id, started_at);
-- One each: SQLite uses such an index only for the very condition it has.
CREATE INDEX segments_pending ON segments (started_at) WHERE state = 'pending';
CREATE INDEX segments_held ON segments (started_at) WHERE state = 'held';
CREATE INDEX segments_failed ON segments (started_at) WHERE state = 'failed';
CREATE INDEX segments_audio ON segments (started_at) WHERE audio_path IS NOT NULL;
CREATE INDEX segments_dictation ON segments (dictation) WHERE dictation IS NOT NULL;
CREATE INDEX segments_deletion ON segments (deletion_id) WHERE deletion_id IS NOT NULL;

CREATE TABLE spans (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL CHECK (kind IN ('gap', 'away', 'playback', 'dictation')),
  reason TEXT,
  started_at INTEGER NOT NULL,
  -- NULL while it lasts.
  ended_at INTEGER,
  utc_offset INTEGER NOT NULL,
  -- Of a dictation: its id in History, and what it was saved as.
  history_id TEXT UNIQUE,
  saved_as TEXT,
  edited INTEGER NOT NULL DEFAULT 0,
  private INTEGER NOT NULL DEFAULT 0,
  worded INTEGER NOT NULL DEFAULT 0,
  deletion_id INTEGER
);

CREATE INDEX spans_started ON spans (started_at);
CREATE INDEX spans_deletion ON spans (deletion_id) WHERE deletion_id IS NOT NULL;

CREATE TABLE deletions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  -- 'range', 'items', or 'keep' (too old for the Keep setting).
  kind TEXT NOT NULL,
  from_at INTEGER,
  to_at INTEGER,
  -- 'open': hidden, and can be undone. 'doomed': cannot be undone any more.
  -- 'clearing': its rows are gone, the write-ahead log or a file is not yet.
  -- 'erased': nothing is left.
  state TEXT NOT NULL
);

-- What was deleted one by one, so nothing adds it again: a phrase's uuid, or
-- a dictation's id in History.
CREATE TABLE deleted_items (
  item TEXT PRIMARY KEY,
  deletion_id INTEGER NOT NULL
) WITHOUT ROWID;

-- Audio files to remove, until they are gone. A file another program holds
-- stays here and is tried again.
CREATE TABLE doomed_files (
  path TEXT PRIMARY KEY,
  deletion_id INTEGER
) WITHOUT ROWID;

CREATE TABLE drafts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  made_at INTEGER NOT NULL,
  -- Either a file, with what the app needs to see whether it was edited, or
  -- a note in History.
  file TEXT,
  fingerprint TEXT,
  history_id TEXT,
  -- Something it was made from was deleted since.
  lost_source INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX drafts_history ON drafts (history_id) WHERE history_id IS NOT NULL;

-- `item` is a phrase's id, or a dictation's below zero.
CREATE TABLE draft_segments (
  draft_id INTEGER NOT NULL,
  item INTEGER NOT NULL,
  PRIMARY KEY (draft_id, item)
) WITHOUT ROWID;

CREATE INDEX draft_segments_item ON draft_segments (item);

CREATE TABLE disclosures (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  at INTEGER NOT NULL,
  recipient TEXT NOT NULL,
  from_at INTEGER NOT NULL,
  to_at INTEGER NOT NULL,
  phrases INTEGER NOT NULL,
  words INTEGER NOT NULL
);

CREATE INDEX disclosures_from ON disclosures (from_at);

-- The weekly tables there are: words_<week>_<copy>.
CREATE TABLE shelves (
  week INTEGER PRIMARY KEY,
  copy INTEGER NOT NULL
);
