ALTER TABLE kg_sources ADD COLUMN project_id TEXT REFERENCES projects(id) ON DELETE CASCADE;
CREATE INDEX idx_kg_sources_project ON kg_sources(project_id);
