-- Content-addressed Trial configurations; identical content shares one row.
CREATE TABLE variants (
  id TEXT PRIMARY KEY,
  digest TEXT NOT NULL UNIQUE,
  spec_json TEXT NOT NULL,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  tokens_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  used_at TEXT
);
