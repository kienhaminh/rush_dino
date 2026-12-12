-- Scope local text and render jobs to the linked computer, requesting bot and chat.
ALTER TABLE space_local_jobs ADD COLUMN kind TEXT NOT NULL DEFAULT 'check';
ALTER TABLE space_local_jobs ADD COLUMN actor TEXT NOT NULL DEFAULT '';
ALTER TABLE space_local_jobs ADD COLUMN conversation TEXT NOT NULL DEFAULT '';
