-- One more kind of stretch, 'unconfirmed': Scribe asked whether anybody was
-- still there and nobody answered. Other stretches are time without talk; this
-- one lies over the phrases that were heard in it.
--
-- SQLite can't change a CHECK, so the table is written again. The rows keep
-- their ids, which phrases and drafts name, and no id is ever given twice.
CREATE TABLE spans_again (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL
    CHECK (kind IN ('gap', 'away', 'playback', 'dictation', 'unconfirmed')),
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

INSERT INTO spans_again
  (id, kind, reason, started_at, ended_at, utc_offset, history_id, saved_as, edited, private,
   worded, deletion_id)
SELECT id, kind, reason, started_at, ended_at, utc_offset, history_id, saved_as, edited, private,
  worded, deletion_id
FROM spans;

DELETE FROM sqlite_sequence WHERE name = 'spans_again';
INSERT INTO sqlite_sequence (name, seq)
SELECT 'spans_again', seq FROM sqlite_sequence WHERE name = 'spans';

DROP TABLE spans;
ALTER TABLE spans_again RENAME TO spans;

CREATE INDEX spans_started ON spans (started_at);
CREATE INDEX spans_deletion ON spans (deletion_id) WHERE deletion_id IS NOT NULL;
