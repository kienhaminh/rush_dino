-- Prompt cache usage and last-call context size per recorded turn.
ALTER TABLE usage_metrics ADD COLUMN cache_read_tokens INTEGER;
ALTER TABLE usage_metrics ADD COLUMN cache_write_tokens INTEGER;
ALTER TABLE usage_metrics ADD COLUMN context_tokens INTEGER;
