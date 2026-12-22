-- Sunset legacy server-side Knowledge, promotions, space_edits, and space_results tables.
-- Keeps knowledge_revisions, context_policy_bindings, context_policy_turns, document_reviews, and spaces intact.

DROP VIEW IF EXISTS dream_eligible_internal_knowledge;

DROP TRIGGER IF EXISTS remember_withdrawn_knowledge;
DROP TRIGGER IF EXISTS remember_replaced_knowledge;
DROP TRIGGER IF EXISTS allow_reshared_knowledge;
DROP TRIGGER IF EXISTS dream_archive_promotion;
DROP TRIGGER IF EXISTS dream_archive_promotion_status;

DROP TABLE IF EXISTS dream_internal_knowledge;
DROP TABLE IF EXISTS context_promotions;
DROP TABLE IF EXISTS knowledge_turn_releases;
DROP TABLE IF EXISTS knowledge_active_releases;
DROP TABLE IF EXISTS knowledge_releases;
DROP TABLE IF EXISTS knowledge_reviews;
DROP TABLE IF EXISTS knowledge_shares;
DROP TABLE IF EXISTS knowledge_share_withdrawals;
DROP TABLE IF EXISTS knowledge_index_progress;
DROP TABLE IF EXISTS space_edits;
DROP TABLE IF EXISTS space_results;
