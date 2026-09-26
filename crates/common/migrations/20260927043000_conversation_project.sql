-- Nullable project binding for conversations; existing history stays unbound.
ALTER TABLE conversations ADD COLUMN project_id TEXT REFERENCES projects(id) ON DELETE SET NULL;
CREATE INDEX idx_conversations_project_updated ON conversations(project_id, updated_at DESC);
