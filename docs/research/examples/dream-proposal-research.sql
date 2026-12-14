-- RushDino Dreaming research queries for an isolated, read-only SQLite snapshot.
-- These queries return counters and identifiers. Use the authenticated detail API
-- to view permitted texts and reasons after checking evidence visibility.
-- Each statement runs independently. NULL denotes missing information.

-- 1. What happened to each cohort of drafts? The latest recorded decision wins.
WITH latest AS (
  SELECT e.* FROM dream_proposal_events e
  WHERE e.id=(SELECT MAX(id) FROM dream_proposal_events WHERE proposal_id=e.proposal_id)
), usage AS (
  SELECT proposal_id, COUNT(*) AS calls,
         CASE WHEN COUNT(tokens)=COUNT(*) THEN SUM(tokens) END AS tokens,
         CASE WHEN COUNT(cost_micro_usd)=COUNT(*) THEN SUM(cost_micro_usd) END AS cost
  FROM dream_proposal_usage GROUP BY proposal_id
)
SELECT date(p.created_at) AS proposed_utc, p.kind, e.status, COUNT(*) AS drafts,
       COUNT(u.calls) AS drafts_with_attributed_calls,
       COUNT(u.cost) AS drafts_with_complete_prices,
       SUM(u.tokens) AS known_tokens, ROUND(SUM(u.cost)/1000000.0,6) AS known_usd
FROM dream_proposals p JOIN latest e ON e.proposal_id=p.id
LEFT JOIN usage u ON u.proposal_id=p.id
GROUP BY proposed_utc,p.kind,e.status ORDER BY proposed_utc DESC,p.kind,e.status;

-- 2. Which checks cost the most? Token counts already include cache reads.
SELECT stage,model,COUNT(*) AS calls,COUNT(DISTINCT proposal_id) AS proposals,
       SUM(tokens) AS known_tokens, SUM(cache_read_tokens) AS known_cache_read_tokens,
       COUNT(*)-COUNT(cost_micro_usd) AS unpriced_calls,
       ROUND(SUM(cost_micro_usd)/1000000.0,6) AS known_usd
FROM dream_proposal_usage GROUP BY stage,model ORDER BY known_usd DESC;

-- 3. How often did each simulated case improve, regress or fail to yield a result?
WITH trials AS (
  SELECT e.id,e.proposal_id,json_extract(e.data_json,'$.suite') AS suite,
         json_extract(c.value,'$.id') AS scenario,
         json_extract(c.value,'$.baseline.status') AS old_result,
         json_extract(c.value,'$.candidate.status') AS new_result
  FROM dream_proposal_events e JOIN json_each(e.data_json,'$.cases') c
  WHERE json_type(e.data_json,'$.suite')='text' AND c.type='object'
)
SELECT suite,scenario,COUNT(*) AS trials,COUNT(DISTINCT proposal_id) AS drafts,
       SUM(old_result='fail' AND new_result='pass') AS improvements,
       SUM(old_result='pass' AND new_result='fail') AS regressions,
       SUM(old_result='inconclusive' OR new_result='inconclusive') AS inconclusive
FROM trials GROUP BY suite,scenario ORDER BY suite,scenario;

-- 4. Follow the timeline of the latest 30 proposals. Remove LIMIT for all history.
-- Measurement events are rolling windows. Do not sum savings across events.
WITH recent AS (SELECT id,created_at,kind FROM dream_proposals ORDER BY created_at DESC,id DESC LIMIT 30)
SELECT p.id AS proposal_id,p.kind,e.id AS event_sequence,e.dream_id,e.created_at,e.status,
       json_extract(e.data_json,'$.observedTasks') AS matched_pairs,
       json_extract(e.data_json,'$.savingsUsd') AS estimated_savings_usd,
       '/api/metrics/dreaming/proposals/' || p.id AS operator_detail
FROM recent p JOIN dream_proposal_events e ON e.proposal_id=p.id
ORDER BY p.created_at DESC,p.id,e.id;
