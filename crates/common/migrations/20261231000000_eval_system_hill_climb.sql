-- System-level hill-climb from Main, delegation traces, role-split costs, token caps, and change bundles.

ALTER TABLE eval_runs ADD COLUMN mode TEXT NOT NULL DEFAULT 'hill_climb';
ALTER TABLE eval_runs ADD COLUMN bot_cost_usd REAL NOT NULL DEFAULT 0.0;
ALTER TABLE eval_runs ADD COLUMN judge_cost_usd REAL NOT NULL DEFAULT 0.0;
ALTER TABLE eval_runs ADD COLUMN optimizer_cost_usd REAL NOT NULL DEFAULT 0.0;
ALTER TABLE eval_runs ADD COLUMN total_tokens INTEGER NOT NULL DEFAULT 0;
ALTER TABLE eval_runs ADD COLUMN diagnosis_json TEXT NOT NULL DEFAULT '[]';

ALTER TABLE eval_iterations ADD COLUMN target_bot TEXT NOT NULL DEFAULT '';
ALTER TABLE eval_iterations ADD COLUMN target_surface TEXT NOT NULL DEFAULT '';
ALTER TABLE eval_iterations ADD COLUMN target_skill TEXT;
ALTER TABLE eval_iterations ADD COLUMN delegation_traces_json TEXT NOT NULL DEFAULT '[]';

ALTER TABLE eval_prompt_versions ADD COLUMN bundle_id TEXT;

CREATE INDEX IF NOT EXISTS idx_eval_prompt_versions_bundle
    ON eval_prompt_versions(bundle_id);
