-- One operator per RushDino database; credential rotation never changes identity.
CREATE TABLE IF NOT EXISTS orchestration_operator (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    operator_id TEXT NOT NULL UNIQUE
);
