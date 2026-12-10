-- Evidence is identified by stage and item, independently of the scan checkpoint.
CREATE TABLE dream_judge_retries (
    stage TEXT NOT NULL,
    item_key TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '{}',
    last_dream TEXT NOT NULL,
    PRIMARY KEY (stage, item_key)
);

CREATE TRIGGER dream_retries_for_deleted_message AFTER DELETE ON messages
BEGIN
    DELETE FROM dream_judge_retries
     WHERE stage IN ('gather', 'measure') AND item_key = OLD.id;
END;
