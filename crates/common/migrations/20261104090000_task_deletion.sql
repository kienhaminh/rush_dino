-- Hide Tasks without deleting their durable execution history or changing their reason.
ALTER TABLE tasks ADD COLUMN deleted_at TEXT;
