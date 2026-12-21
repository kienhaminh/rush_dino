-- Drop retired and unreferenced tables (team rooms, prompt epochs, old approval/shell/context tables) and their dead triggers.
DROP TRIGGER IF EXISTS conversation_feed_epoch_insert;
DROP TRIGGER IF EXISTS conversation_feed_epoch_update;
DROP TRIGGER IF EXISTS conversation_feed_epoch_delete;
DROP TRIGGER IF EXISTS conversation_feed_approval_insert;
DROP TRIGGER IF EXISTS conversation_feed_approval_update;
DROP TRIGGER IF EXISTS conversation_feed_approval_delete;

DROP TABLE IF EXISTS team_room_wakes;
DROP TABLE IF EXISTS team_room_tasks;
DROP TABLE IF EXISTS team_room_posts;
DROP TABLE IF EXISTS team_room_members;
DROP TABLE IF EXISTS team_rooms;

DROP TABLE IF EXISTS conversation_epoch_history;
DROP TABLE IF EXISTS conversation_epochs;
DROP TABLE IF EXISTS epoch_retention_state;
DROP TABLE IF EXISTS prompt_epochs;

DROP TABLE IF EXISTS approval_checkpoints;
DROP TABLE IF EXISTS approval_requests;
DROP TABLE IF EXISTS process_start_operations;
DROP TABLE IF EXISTS durable_shells;
DROP TABLE IF EXISTS shell_reviews;
DROP TABLE IF EXISTS shell_inflight;
DROP TABLE IF EXISTS turn_checkpoints;
DROP TABLE IF EXISTS reviewed_folders;

DROP TABLE IF EXISTS space_legacy_imports;
DROP TABLE IF EXISTS context_result_receipts;
DROP TABLE IF EXISTS context_result_recoveries;
DROP TABLE IF EXISTS knowledge_bundle_imports;
