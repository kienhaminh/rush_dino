-- Applied inside db::identity's deferred-foreign-key transaction, after rekeying
-- structured references. One canonical UUID, one human-readable address.
CREATE TABLE bot_file_rekeys (old_id TEXT PRIMARY KEY, new_id TEXT NOT NULL UNIQUE);
INSERT INTO bot_file_rekeys SELECT id, account_id FROM bots WHERE id <> account_id;
DROP TRIGGER IF EXISTS bots_assign_account_id;
ALTER TABLE bots ADD COLUMN slug TEXT NOT NULL DEFAULT '';
ALTER TABLE bots ADD COLUMN is_main INTEGER NOT NULL DEFAULT 0 CHECK (is_main IN (0,1));
UPDATE bots SET slug=id, is_main=(id='main'), id=account_id;
DROP INDEX idx_bots_account_id;
ALTER TABLE bots DROP COLUMN account_id;
CREATE UNIQUE INDEX bots_slug ON bots(slug COLLATE NOCASE);
CREATE UNIQUE INDEX bots_primary ON bots(is_main) WHERE is_main=1;

CREATE TRIGGER bot_identity_insert BEFORE INSERT ON bots
WHEN NEW.id IS NULL OR length(NEW.id) <> 36 OR
     NEW.id NOT GLOB '????????-????-????-????-????????????' OR
     length(replace(NEW.id,'-','')) <> 32 OR NEW.id GLOB '*[^a-f0-9-]*' OR
     trim(NEW.slug) = '' OR (lower(NEW.slug)='main') <> NEW.is_main
BEGIN SELECT RAISE(ABORT, 'Invalid bot UUID, slug or role'); END;
CREATE TRIGGER bot_identity_fixed BEFORE UPDATE OF id,slug,is_main ON bots
WHEN OLD.id IS NOT NEW.id OR OLD.slug IS NOT NEW.slug OR OLD.is_main IS NOT NEW.is_main
BEGIN SELECT RAISE(ABORT, 'Bot identity is immutable'); END;
CREATE TRIGGER bot_primary_protected BEFORE DELETE ON bots WHEN OLD.is_main=1
BEGIN SELECT RAISE(ABORT, 'Cannot delete the primary bot'); END;
