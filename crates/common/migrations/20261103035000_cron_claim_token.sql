-- Identify each scheduler claim so stale workers cannot consume or release a newer claim.
ALTER TABLE cron_jobs ADD COLUMN claim_token TEXT;
