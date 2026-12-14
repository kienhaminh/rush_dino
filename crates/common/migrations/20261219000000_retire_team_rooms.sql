-- Preserve historical discussions, task links and existing policy memberships.
-- Unfinished work needs a new owner decision before ordinary board auto-pull.
INSERT INTO bot_task_notes (id, task_id, author, body, created_at)
SELECT lower(hex(randomblob(16))), t.id, 'system',
       'Team Room retired. Previous status: ' || t.status || '. Check dependencies and prior work before resuming.',
       strftime('%Y-%m-%dT%H:%M:%fZ','now')
FROM bot_tasks t JOIN team_room_tasks r ON r.task_id=t.id
WHERE t.status <> 'done';

UPDATE bot_tasks SET status='blocked', updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE status <> 'done' AND id IN (SELECT task_id FROM team_room_tasks);

UPDATE agent_messages SET state='failed', read=1, failure_reason='Team Room retired'
WHERE from_agent='system:room' AND state IN ('pending','processing');

UPDATE team_room_wakes SET state='skipped', done_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE state='pending';

UPDATE team_rooms SET phase='closed', outcome='cancelled',
       updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'), closed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE phase <> 'closed';
