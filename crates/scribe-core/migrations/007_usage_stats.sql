CREATE TABLE daily_totals (
  day TEXT NOT NULL,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  amount INTEGER NOT NULL,
  PRIMARY KEY (day, kind, name)
) WITHOUT ROWID;

CREATE TABLE app_names (
  exe TEXT PRIMARY KEY,
  name TEXT NOT NULL
) WITHOUT ROWID;

INSERT OR IGNORE INTO settings (key, value, updated_at)
VALUES (
  'usage_stats_since',
  strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
  strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
);
