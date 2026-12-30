-- One row: which database this is, the last number given to a change, and how
-- many days transcriptions stay (0 is for good).
CREATE TABLE state (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  hub TEXT NOT NULL,
  seq INTEGER NOT NULL,
  keep_days INTEGER NOT NULL
);
INSERT INTO state (one, hub, seq, keep_days) VALUES (1, lower(hex(randomblob(16))), 0, 0);

-- Times are in milliseconds since 1970, UTC.
CREATE TABLE entries (
  n INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE,
  -- The number of the newest change, for devices that fetch what is new.
  seq INTEGER NOT NULL UNIQUE,
  rev INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('note', 'dictation')),
  text TEXT NOT NULL,
  summary TEXT NOT NULL,
  made INTEGER NOT NULL,
  offset_minutes INTEGER,
  started INTEGER,
  stopped INTEGER,
  origin TEXT,
  saved_by TEXT,
  copy_of TEXT,
  -- Who sent the newest version: a device's id, 'page' or 'assistant'.
  writer TEXT NOT NULL,
  word_count INTEGER NOT NULL,
  -- A mark (hash) of the text, and those of its older versions, newest first.
  mark TEXT NOT NULL,
  older TEXT NOT NULL
);
CREATE INDEX entries_newest ON entries (kind, made DESC, id DESC);

-- Ids that were deleted by hand. They never come back.
CREATE TABLE removed (
  id TEXT PRIMARY KEY,
  seq INTEGER NOT NULL UNIQUE
) WITHOUT ROWID;

-- The search index. It holds no text of its own, and with secure-delete the
-- words of a deleted entry leave it at once.
CREATE VIRTUAL TABLE words USING fts5(
  text, summary,
  content = 'entries', content_rowid = 'n',
  tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO words (words, rank) VALUES ('secure-delete', 1);

CREATE TRIGGER entries_added AFTER INSERT ON entries BEGIN
  INSERT INTO words (rowid, text, summary) VALUES (new.n, new.text, new.summary);
END;
CREATE TRIGGER entries_deleted AFTER DELETE ON entries BEGIN
  INSERT INTO words (words, rowid, text, summary) VALUES ('delete', old.n, old.text, old.summary);
END;
CREATE TRIGGER entries_changed AFTER UPDATE OF text, summary ON entries BEGIN
  INSERT INTO words (words, rowid, text, summary) VALUES ('delete', old.n, old.text, old.summary);
  INSERT INTO words (rowid, text, summary) VALUES (new.n, new.text, new.summary);
END;

-- A device whose key was taken away keeps its name here, for the entries it made.
CREATE TABLE devices (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  mark TEXT UNIQUE,
  made INTEGER NOT NULL,
  used INTEGER
) WITHOUT ROWID;

-- Browsers that are signed in.
CREATE TABLE sessions (
  mark TEXT PRIMARY KEY,
  password TEXT NOT NULL,
  made INTEGER NOT NULL,
  used INTEGER NOT NULL
) WITHOUT ROWID;
