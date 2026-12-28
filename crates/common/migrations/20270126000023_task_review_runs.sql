-- Bind a claimed review to its own cancellable run, independent of the worker.
ALTER TABLE task_reviews ADD COLUMN review_run_id TEXT;
