-- The guest check: when "Someone's here" was pressed and what was answered.
-- The last row says whether listening has to wait. Never what anybody said.
CREATE TABLE guest_checks (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  choice TEXT NOT NULL
    CHECK (choice IN ('someone_is_here', 'everyone_said_yes', 'stay_paused'))
);
