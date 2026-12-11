-- Successful context compaction consumes older measurements durably (ADR 0005).
ALTER TABLE conversations ADD COLUMN context_compacted_at TEXT;
