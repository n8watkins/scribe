ALTER TABLE transcripts ADD COLUMN saved_by TEXT;
ALTER TABLE transcripts ADD COLUMN backup_after TEXT;

CREATE TABLE assistants (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  key_hash TEXT UNIQUE,
  dictations TEXT NOT NULL,
  notes TEXT NOT NULL,
  created_at TEXT NOT NULL,
  first_seen_at TEXT,
  last_used_at TEXT,
  disconnected_at TEXT
);

CREATE TABLE assistant_activity (
  id INTEGER PRIMARY KEY,
  assistant_id TEXT NOT NULL,
  at TEXT NOT NULL,
  action TEXT NOT NULL,
  entries INTEGER NOT NULL DEFAULT 0,
  oldest_day TEXT,
  note_id TEXT
);

CREATE INDEX assistant_activity_at ON assistant_activity (at);

CREATE TABLE suggestions (
  id TEXT PRIMARY KEY,
  heard TEXT NOT NULL,
  heard_key TEXT NOT NULL,
  written TEXT NOT NULL,
  reason TEXT,
  source TEXT NOT NULL,
  assistant_id TEXT,
  transcript_ids TEXT NOT NULL DEFAULT '[]',
  state TEXT NOT NULL,
  undos INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  decided_at TEXT,
  UNIQUE (heard_key, written)
);
