-- Existing Spaces keep their operator-linked folders. Newly created Spaces own a storage directory.
ALTER TABLE spaces ADD COLUMN managed INTEGER NOT NULL DEFAULT 0 CHECK (managed IN (0, 1));
