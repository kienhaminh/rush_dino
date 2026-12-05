-- Drop legacy per-bot contract/oversight columns (`owns`, `anti_jobs`, `oversight`, `proof_requirements`)
-- from `bots` and `oversight_override` from `agent_messages`. Bots now run with full autonomy
-- inside host boundaries and manage rules/seat notes directly (see docs/features/team.md).
ALTER TABLE bots DROP COLUMN owns;
ALTER TABLE bots DROP COLUMN anti_jobs;
ALTER TABLE bots DROP COLUMN oversight;
ALTER TABLE bots DROP COLUMN proof_requirements;
ALTER TABLE agent_messages DROP COLUMN oversight_override;
