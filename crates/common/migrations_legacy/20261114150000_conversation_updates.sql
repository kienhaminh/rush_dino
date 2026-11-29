-- Bounded display invalidations commit with their sources (ADR 0031, 0101).
CREATE INDEX conversation_progress_final ON user_notifications(conversation_id,final_message_id)
    WHERE kind='progress' AND final_message_id IS NOT NULL;
CREATE INDEX conversation_progress_order ON user_notifications(conversation_id,created_at)
    WHERE kind='progress';
CREATE TABLE conversation_change_meta (
    id INTEGER PRIMARY KEY CHECK(id=1),
    head INTEGER NOT NULL DEFAULT 0,
    pruned_through INTEGER NOT NULL DEFAULT 0
);
INSERT INTO conversation_change_meta(id) VALUES(1);
CREATE TABLE conversation_changes (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL
);
CREATE INDEX conversation_changes_conversation_seq ON conversation_changes(conversation_id,seq);
CREATE TRIGGER conversation_changes_bound AFTER INSERT ON conversation_changes BEGIN
    UPDATE conversation_change_meta SET head=NEW.seq,
        pruned_through=max(pruned_through,NEW.seq-65536) WHERE id=1;
    DELETE FROM conversation_changes WHERE seq <= (SELECT pruned_through FROM conversation_change_meta WHERE id=1);
END;
CREATE TABLE conversation_feed_generations (
    conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
    generation TEXT NOT NULL DEFAULT (lower(hex(randomblob(16))))
);
INSERT INTO conversation_feed_generations(conversation_id) SELECT id FROM conversations;
CREATE TRIGGER conversation_feed_create AFTER INSERT ON conversations BEGIN
    INSERT INTO conversation_feed_generations(conversation_id) VALUES(NEW.id);
END;
CREATE TRIGGER conversation_feed_update AFTER UPDATE ON conversations BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.id,'state','');
END;
CREATE TRIGGER conversation_feed_epoch_insert AFTER INSERT ON conversation_epochs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;
CREATE TRIGGER conversation_feed_epoch_update AFTER UPDATE ON conversation_epochs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;
CREATE TRIGGER conversation_feed_epoch_delete AFTER DELETE ON conversation_epochs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
END;
CREATE TRIGGER conversation_feed_message_insert AFTER INSERT ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.id);
END;
CREATE TRIGGER conversation_feed_message_update AFTER UPDATE ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.id);
END;
CREATE TRIGGER conversation_feed_message_delete AFTER DELETE ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.id);
END;
CREATE TRIGGER conversation_feed_notification_insert AFTER INSERT ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message','notification:'||NEW.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'message',NEW.final_message_id WHERE NEW.final_message_id IS NOT NULL;
END;
CREATE TRIGGER conversation_feed_notification_update AFTER UPDATE ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message','notification:'||OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message','notification:'||NEW.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'message',OLD.final_message_id WHERE OLD.final_message_id IS NOT NULL;
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'message',NEW.final_message_id WHERE NEW.final_message_id IS NOT NULL;
END;
CREATE TRIGGER conversation_feed_notification_delete AFTER DELETE ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message','notification:'||OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'message',OLD.final_message_id WHERE OLD.final_message_id IS NOT NULL;
END;
CREATE TRIGGER conversation_feed_trace_insert AFTER INSERT ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.message_id);
END;
CREATE TRIGGER conversation_feed_trace_update AFTER UPDATE ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.message_id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.message_id);
END;
CREATE TRIGGER conversation_feed_trace_delete AFTER DELETE ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.message_id);
END;
CREATE TRIGGER conversation_feed_run_insert AFTER INSERT ON runtime_runs WHEN NEW.conversation_id IS NOT NULL BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'run',NEW.id);
END;
CREATE TRIGGER conversation_feed_run_update AFTER UPDATE ON runtime_runs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'run',OLD.id WHERE OLD.conversation_id IS NOT NULL;
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'run',NEW.id WHERE NEW.conversation_id IS NOT NULL;
END;
CREATE TRIGGER conversation_feed_run_delete AFTER DELETE ON runtime_runs WHEN OLD.conversation_id IS NOT NULL BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'run',OLD.id);
END;
CREATE TRIGGER conversation_feed_approval_insert AFTER INSERT ON approval_requests BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=NEW.run_id),CASE WHEN json_valid(NEW.request_json) THEN json_extract(NEW.request_json,'$.conversationId') END,''),'state','');
END;
CREATE TRIGGER conversation_feed_approval_update AFTER UPDATE ON approval_requests BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=OLD.run_id),CASE WHEN json_valid(OLD.request_json) THEN json_extract(OLD.request_json,'$.conversationId') END,''),'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=NEW.run_id),CASE WHEN json_valid(NEW.request_json) THEN json_extract(NEW.request_json,'$.conversationId') END,''),'state','');
END;
CREATE TRIGGER conversation_feed_approval_delete AFTER DELETE ON approval_requests BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=OLD.run_id),CASE WHEN json_valid(OLD.request_json) THEN json_extract(OLD.request_json,'$.conversationId') END,''),'state','');
END;
CREATE TRIGGER conversation_feed_usage_insert AFTER INSERT ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;
CREATE TRIGGER conversation_feed_usage_update AFTER UPDATE ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;
CREATE TRIGGER conversation_feed_usage_delete AFTER DELETE ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
END;
