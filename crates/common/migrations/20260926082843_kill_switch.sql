CREATE TABLE kill_switch (
  singleton INTEGER PRIMARY KEY NOT NULL CHECK (singleton = 1),
  engaged INTEGER NOT NULL CHECK (engaged IN (0, 1)),
  changed_by TEXT NOT NULL,
  changed_at TEXT NOT NULL
);
