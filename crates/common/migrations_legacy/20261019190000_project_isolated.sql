-- An Isolated Project's dream raises no Observation about the user to the global scope (ADR 0035, #318).
ALTER TABLE projects ADD COLUMN isolated INTEGER NOT NULL DEFAULT 0;
