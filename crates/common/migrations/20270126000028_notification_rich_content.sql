-- Preserve structured chat content while keeping existing text-only notifications readable.
ALTER TABLE user_notifications ADD COLUMN rich_content TEXT;
