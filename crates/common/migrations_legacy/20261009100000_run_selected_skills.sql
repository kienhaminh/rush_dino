ALTER TABLE runtime_runs
  ADD COLUMN selected_skills_json TEXT NOT NULL DEFAULT '[]';
