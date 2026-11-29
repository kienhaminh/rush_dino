-- Preserve opaque Anthropic blocks for tool-round replay (ADR 0081).
ALTER TABLE messages ADD COLUMN anthropic_content TEXT;
