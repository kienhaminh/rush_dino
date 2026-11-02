-- Add measured TTFT sums and counts to daily purpose rollups; only measured nonnegative integer values count.
ALTER TABLE trace_purpose_rollups
  ADD COLUMN ttft_sum_ms INTEGER NOT NULL DEFAULT 0;

ALTER TABLE trace_purpose_rollups
  ADD COLUMN ttft_count INTEGER NOT NULL DEFAULT 0;
