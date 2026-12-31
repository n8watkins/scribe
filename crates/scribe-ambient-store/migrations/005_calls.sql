-- Recorded calls (docs/CALLS.md): one row each, and whose words a phrase of a
-- call is. The two sides overlap in time.
CREATE TABLE calls (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  -- The name of its folder: calls/<uuid>.
  uuid TEXT NOT NULL UNIQUE,
  -- The call app, as Windows names it and as a person does.
  app_key TEXT NOT NULL,
  app_name TEXT NOT NULL,
  -- When the user said that everyone agreed.
  agreed_at INTEGER NOT NULL,
  started_at INTEGER NOT NULL,
  -- NULL while it lasts, and after a crash until the next start.
  ended_at INTEGER,
  -- Why it ended: the list is in src/calls.rs, since SQLite can't change a
  -- CHECK.
  ended_by TEXT,
  utc_offset INTEGER NOT NULL,
  -- What Them is, 'app' alone or 'everything' the PC plays. NULL until it is
  -- known, which is when the sound is first opened.
  captures TEXT,
  -- The deletion that hides the whole call.
  deletion_id INTEGER,
  CHECK ((ended_at IS NULL) = (ended_by IS NULL))
);

CREATE INDEX calls_started ON calls (started_at);

-- Both or neither, on a phrase and on a gap.
ALTER TABLE segments ADD COLUMN call_id INTEGER;
ALTER TABLE segments ADD COLUMN side TEXT
  CHECK ((side IS NULL) = (call_id IS NULL) AND (side IS NULL OR side IN ('me', 'them')));
ALTER TABLE spans ADD COLUMN call_id INTEGER;
ALTER TABLE spans ADD COLUMN side TEXT
  CHECK ((side IS NULL) = (call_id IS NULL) AND (side IS NULL OR side IN ('me', 'them')));

CREATE INDEX segments_call ON segments (call_id, started_at) WHERE call_id IS NOT NULL;
CREATE INDEX spans_call ON spans (call_id, started_at) WHERE call_id IS NOT NULL;

-- One call is one conversation, and the other way round.
ALTER TABLE conversations ADD COLUMN call_id INTEGER;
CREATE UNIQUE INDEX conversations_call ON conversations (call_id) WHERE call_id IS NOT NULL;
