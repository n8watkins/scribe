ALTER TABLE transcripts ADD COLUMN started_at TEXT;
ALTER TABLE transcripts ADD COLUMN stopped_at TEXT;
ALTER TABLE transcripts ADD COLUMN utc_offset_minutes INTEGER;
ALTER TABLE transcripts ADD COLUMN origin TEXT;

CREATE TABLE IF NOT EXISTS hotkey_uses (
  date TEXT NOT NULL,
  action TEXT NOT NULL,
  uses INTEGER NOT NULL,
  PRIMARY KEY (date, action)
);

INSERT OR IGNORE INTO settings (key, value, updated_at)
VALUES (
  'hotkey_uses_since',
  strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
  strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
);
