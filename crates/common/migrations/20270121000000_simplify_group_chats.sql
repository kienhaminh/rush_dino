-- Retire the group hearing / rounds / speakers / DAG parts state machine.
-- Keep group_chats, group_members, group_messages, group_wakes and group_absences.
DROP TABLE IF EXISTS group_part_waits;
DROP TABLE IF EXISTS group_parts;
DROP TABLE IF EXISTS group_speakers;
DROP TABLE IF EXISTS group_rounds;
