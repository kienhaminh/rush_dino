-- Detached execution owners must observe a kill even if it is immediately released (ADR 0088).
ALTER TABLE kill_switch ADD COLUMN generation INTEGER NOT NULL DEFAULT 0;
