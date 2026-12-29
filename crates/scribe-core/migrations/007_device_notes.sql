CREATE TABLE note_devices (
  folder TEXT PRIMARY KEY,
  name TEXT NOT NULL
);

CREATE TABLE device_notes (
  id TEXT PRIMARY KEY,
  folder TEXT NOT NULL,
  rev INTEGER NOT NULL,
  state TEXT NOT NULL,
  text TEXT NOT NULL,
  created_at TEXT NOT NULL,
  utc_offset_minutes INTEGER,
  started_at TEXT,
  stopped_at TEXT,
  word_count INTEGER NOT NULL,
  character_count INTEGER NOT NULL,
  analysis TEXT,
  origin TEXT,
  saved_by TEXT
);

CREATE INDEX device_notes_created_at ON device_notes (created_at) WHERE state = 'shown';

CREATE TABLE sent_notes (
  id TEXT PRIMARY KEY,
  path TEXT,
  rev INTEGER NOT NULL,
  hash TEXT NOT NULL,
  removed INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  utc_offset_minutes INTEGER
);

CREATE TABLE note_files (
  path TEXT PRIMARY KEY,
  sha TEXT NOT NULL
);

-- The columns of both halves have the same types, and neither half is a join:
-- else SQLite reads and sorts every entry for one page.
CREATE VIEW all_entries AS
  SELECT id, text, created_at, duration_ms, word_count, character_count, model_id, language,
         output_mode, paste_method, transcription_latency_ms, audio_path,
         COALESCE(is_note, 0) AS is_note, analysis, analysis_model, analysis_created_at,
         started_at, stopped_at, utc_offset_minutes, origin, saved_by,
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
