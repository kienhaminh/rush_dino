-- Each path of an integration, in apply order, with its observed outcome.
CREATE TABLE command_workspace_integration_files (
  integration_id TEXT NOT NULL REFERENCES command_workspace_integrations(id),
  seq INTEGER NOT NULL,
  path TEXT NOT NULL,
  change TEXT NOT NULL CHECK (change IN ('added', 'modified', 'deleted')),
  base_digest TEXT,
  new_digest TEXT,
  state TEXT NOT NULL CHECK (state IN ('pending', 'applying', 'applied', 'already_applied', 'conflict', 'not_applied', 'unknown')),
  phase TEXT CHECK (phase IN ('preflight', 'apply')),
  reason TEXT,
  current_digest TEXT,
  created_dirs TEXT NOT NULL DEFAULT '[]',
  updated_at TEXT NOT NULL,
  PRIMARY KEY (integration_id, seq)
);
