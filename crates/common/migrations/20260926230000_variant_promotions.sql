-- Each promotion of a winning Variant to the live configuration: the pending
-- approval for high-risk changes and the changelog entry once applied.
CREATE TABLE variant_promotions (
  id TEXT PRIMARY KEY,
  experiment_id TEXT NOT NULL REFERENCES experiments(id),
  variant_id TEXT NOT NULL REFERENCES variants(id),
  tier TEXT NOT NULL CHECK (tier IN ('low', 'high')),
  status TEXT NOT NULL CHECK (status IN ('pending', 'applied', 'rejected', 'reverted')),
  changes_json TEXT NOT NULL,
  verdict_input_ids_json TEXT NOT NULL,
  files_json TEXT NOT NULL DEFAULT '[]',
  digest_before TEXT,
  digest_after TEXT,
  created_at TEXT NOT NULL,
  decided_at TEXT,
  reverted_at TEXT
);

CREATE INDEX idx_variant_promotions_created ON variant_promotions(created_at DESC);
