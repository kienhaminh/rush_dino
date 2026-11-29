CREATE TABLE workflow_templates (
  template_id TEXT PRIMARY KEY NOT NULL,
  owner_id TEXT NOT NULL,
  scope_kind TEXT NOT NULL CHECK (scope_kind IN ('operator', 'conversation', 'project')),
  scope_id TEXT NOT NULL,
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
  current_version INTEGER NOT NULL CHECK (current_version > 0),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (owner_id, template_id),
  UNIQUE (owner_id, scope_kind, scope_id, name COLLATE NOCASE)
);

CREATE INDEX idx_workflow_templates_scope_updated
  ON workflow_templates(owner_id, scope_kind, scope_id, updated_at DESC, template_id);

CREATE TRIGGER workflow_templates_identity_immutable
BEFORE UPDATE OF template_id, owner_id, scope_kind, scope_id, name, created_at
ON workflow_templates
BEGIN
  SELECT RAISE(ABORT, 'workflow template identity is immutable');
END;

CREATE TRIGGER workflow_templates_durable
BEFORE DELETE ON workflow_templates
BEGIN
  SELECT RAISE(ABORT, 'workflow templates are durable');
END;

CREATE TABLE workflow_template_versions (
  template_id TEXT NOT NULL,
  owner_id TEXT NOT NULL,
  version INTEGER NOT NULL CHECK (version > 0),
  graph_json TEXT NOT NULL,
  input_schema_json TEXT NOT NULL,
  graph_digest TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (template_id, version),
  FOREIGN KEY (owner_id, template_id)
    REFERENCES workflow_templates(owner_id, template_id) ON DELETE RESTRICT
);

CREATE TRIGGER workflow_template_versions_immutable
BEFORE UPDATE ON workflow_template_versions
BEGIN
  SELECT RAISE(ABORT, 'workflow template versions are immutable');
END;

CREATE TRIGGER workflow_template_versions_durable
BEFORE DELETE ON workflow_template_versions
BEGIN
  SELECT RAISE(ABORT, 'workflow template versions are durable');
END;

CREATE TABLE workflow_template_call_receipts (
  owner_id TEXT NOT NULL,
  scope_kind TEXT NOT NULL CHECK (scope_kind IN ('operator', 'conversation', 'project')),
  scope_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  tool_call_id TEXT NOT NULL,
  operation TEXT NOT NULL CHECK (operation = 'template_save'),
  payload_digest TEXT NOT NULL,
  response_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (owner_id, scope_kind, scope_id, run_id, tool_call_id, operation)
);

CREATE TRIGGER workflow_template_call_receipts_immutable
BEFORE UPDATE ON workflow_template_call_receipts
BEGIN
  SELECT RAISE(ABORT, 'workflow template call receipts are immutable');
END;

CREATE TRIGGER workflow_template_call_receipts_durable
BEFORE DELETE ON workflow_template_call_receipts
BEGIN
  SELECT RAISE(ABORT, 'workflow template call receipts are durable');
END;

CREATE TABLE workflow_template_run_bindings (
  owner_id TEXT NOT NULL,
  scope_kind TEXT NOT NULL CHECK (scope_kind IN ('operator', 'conversation', 'project')),
  scope_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  tool_call_id TEXT NOT NULL,
  work_id TEXT NOT NULL,
  template_id TEXT NOT NULL,
  template_version INTEGER NOT NULL CHECK (template_version > 0),
  request_digest TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (owner_id, scope_kind, scope_id, run_id, tool_call_id),
  UNIQUE (owner_id, work_id),
  FOREIGN KEY (template_id, template_version)
    REFERENCES workflow_template_versions(template_id, version) ON DELETE RESTRICT
);

CREATE TRIGGER workflow_template_run_bindings_immutable
BEFORE UPDATE ON workflow_template_run_bindings
BEGIN
  SELECT RAISE(ABORT, 'workflow template run bindings are immutable');
END;

CREATE TRIGGER workflow_template_run_bindings_durable
BEFORE DELETE ON workflow_template_run_bindings
BEGIN
  SELECT RAISE(ABORT, 'workflow template run bindings are durable');
END;
