-- Eval suites, hill-climb tuning runs, per-iteration trajectories, and prompt version snapshots.

CREATE TABLE IF NOT EXISTS eval_suites (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    format TEXT NOT NULL,
    raw_text TEXT NOT NULL,
    target_bot TEXT,
    target_surface TEXT NOT NULL,
    skill TEXT,
    case_count INTEGER NOT NULL,
    core_count INTEGER NOT NULL,
    holdout_count INTEGER NOT NULL,
    near_miss_count INTEGER NOT NULL,
    invariant_count INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS eval_runs (
    id TEXT PRIMARY KEY,
    suite_id TEXT NOT NULL,
    suite_name TEXT NOT NULL,
    target_bot TEXT NOT NULL,
    target_surface TEXT NOT NULL,
    skill TEXT,
    status TEXT NOT NULL,
    config_json TEXT NOT NULL,
    current_iteration INTEGER NOT NULL DEFAULT 0,
    max_iterations INTEGER NOT NULL,
    baseline_score REAL,
    best_score REAL,
    best_iteration INTEGER,
    total_cost_usd REAL NOT NULL DEFAULT 0.0,
    error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS eval_iterations (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    iteration INTEGER NOT NULL,
    status TEXT NOT NULL,
    candidate_text TEXT NOT NULL,
    diff_text TEXT NOT NULL,
    rationale TEXT NOT NULL DEFAULT '',
    pruned_summary TEXT NOT NULL DEFAULT '',
    guard_errors_json TEXT NOT NULL DEFAULT '[]',
    tier1_score REAL,
    holdout_score REAL,
    overall_score REAL,
    passed_count INTEGER NOT NULL DEFAULT 0,
    total_count INTEGER NOT NULL DEFAULT 0,
    results_json TEXT NOT NULL DEFAULT '[]',
    verdict_reasons_json TEXT NOT NULL DEFAULT '[]',
    cost_usd REAL NOT NULL DEFAULT 0.0,
    wall_ms INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_eval_iterations_run
    ON eval_iterations(run_id, iteration);

CREATE TABLE IF NOT EXISTS eval_prompt_versions (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    iteration INTEGER NOT NULL,
    target_bot TEXT NOT NULL,
    target_surface TEXT NOT NULL,
    skill TEXT,
    before_text TEXT NOT NULL,
    after_text TEXT NOT NULL,
    before_hash TEXT NOT NULL,
    after_hash TEXT NOT NULL,
    applied_at TEXT NOT NULL,
    rolled_back_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_eval_prompt_versions_bot
    ON eval_prompt_versions(target_bot, applied_at DESC);
