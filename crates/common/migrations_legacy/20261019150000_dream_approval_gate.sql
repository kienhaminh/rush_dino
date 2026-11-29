-- The dream approval gate, undo and rejection memory (ADR 0035, #316).
--
-- `gate` is `auto` for a change applied with undo, `approval` for one that waits for the
-- operator, with `gate_reason` saying why. Undo keeps the change's status and sets `undone_at`;
-- a proposal nobody answered is rejected as `not_now` with `decided_by='expiry'`. An undone,
-- rejected or expired change blocks its claim key until two distinct root runs support it again.
ALTER TABLE dream_changes ADD COLUMN gate TEXT CHECK (gate IN ('auto', 'approval'));
ALTER TABLE dream_changes ADD COLUMN gate_reason TEXT;
ALTER TABLE dream_changes ADD COLUMN undone_at TEXT;
ALTER TABLE dream_changes ADD COLUMN decided_by TEXT CHECK (decided_by IN ('operator', 'expiry'));

-- Each dream notifies the operator at most once, about the proposals it left waiting.
ALTER TABLE dream_runs ADD COLUMN approvals INTEGER NOT NULL DEFAULT 0;
ALTER TABLE dream_runs ADD COLUMN notified_at TEXT;
