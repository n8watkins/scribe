-- What the caller must know again after a crash: whether listening is on, how
-- far the day is accounted for, and the dictations under way. Never words.
CREATE TABLE remembered (
  name TEXT PRIMARY KEY,
  value TEXT NOT NULL
) WITHOUT ROWID;
