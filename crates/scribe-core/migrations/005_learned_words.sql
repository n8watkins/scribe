-- Learned words (src/learned_words): the text a transcript had before its
-- first edit, and the rules Scribe learns. Additive only: older builds
-- (the Tauri app shares this database) never read either.
-- No semicolons inside comments: statements are split at them.

ALTER TABLE transcripts ADD COLUMN original_text TEXT;

CREATE TABLE IF NOT EXISTS learned_rules (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  from_text TEXT NOT NULL,
  from_key TEXT NOT NULL,
  to_text TEXT NOT NULL,
  scope TEXT NOT NULL DEFAULT '',
  whole_word INTEGER NOT NULL DEFAULT 1,
  case_preserving INTEGER NOT NULL DEFAULT 1,
  state TEXT NOT NULL DEFAULT 'suggested',
  hits INTEGER NOT NULL DEFAULT 0,
  accepts INTEGER NOT NULL DEFAULT 0,
  undos INTEGER NOT NULL DEFAULT 0,
  score REAL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (scope, from_key, to_text)
);

CREATE INDEX IF NOT EXISTS idx_learned_rules_state
  ON learned_rules(state, scope);
