-- Preserve local withdrawal decisions when an older backup is restored on this server.
CREATE TABLE knowledge_share_withdrawals (
    space_id TEXT NOT NULL, path TEXT NOT NULL, revision TEXT NOT NULL,
    PRIMARY KEY(space_id,path,revision)
);
CREATE TRIGGER remember_withdrawn_knowledge AFTER DELETE ON knowledge_shares BEGIN
    INSERT OR IGNORE INTO knowledge_share_withdrawals VALUES(OLD.space_id,OLD.path,OLD.revision);
END;
CREATE TRIGGER remember_replaced_knowledge AFTER UPDATE OF revision ON knowledge_shares
WHEN OLD.revision <> NEW.revision BEGIN
    INSERT OR IGNORE INTO knowledge_share_withdrawals VALUES(OLD.space_id,OLD.path,OLD.revision);
    DELETE FROM knowledge_share_withdrawals WHERE space_id=NEW.space_id AND path=NEW.path AND revision=NEW.revision;
END;
CREATE TRIGGER allow_reshared_knowledge AFTER INSERT ON knowledge_shares BEGIN
    DELETE FROM knowledge_share_withdrawals WHERE space_id=NEW.space_id AND path=NEW.path AND revision=NEW.revision;
END;
