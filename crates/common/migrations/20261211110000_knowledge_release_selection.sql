-- The operator selects an immutable release for future Space turns. A turn keeps
-- its original selection across retries; NULL means the live working catalogue.
CREATE TABLE knowledge_active_releases (
  space_id TEXT PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
  release_id TEXT NOT NULL,
  FOREIGN KEY(space_id,release_id) REFERENCES knowledge_releases(space_id,id) ON DELETE CASCADE
);
CREATE TABLE knowledge_turn_releases (
  event_id TEXT NOT NULL REFERENCES context_policy_turns(event_id) ON DELETE CASCADE,
  space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
  release_id TEXT,
  PRIMARY KEY(event_id,space_id),
  FOREIGN KEY(space_id,release_id) REFERENCES knowledge_releases(space_id,id) ON DELETE CASCADE
);
