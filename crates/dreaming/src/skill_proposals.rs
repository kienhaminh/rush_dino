//! Generalized skill and SOP proposals with invariant protection and a versioned evaluation history.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::Utc;
use rushdino_common::{
    digest::sha256_hex,
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::{
    runs,
    sim::{self, NewSimEntry},
};
use rushdino_agent::observations::ObservationStore;

const MAX_SKILL_BYTES: usize = 32_768;

fn instructions_for(skill: &str) -> String {
    format!(
        include_str!("../../catalog/prompts/jobs/dreaming/skill-proposal-system.md"),
        skill = skill
    )
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Draft {
    candidate: String,
    rationale: String,
    evidence: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillProposal {
    id: String,
    dream_id: String,
    skill: String,
    base_hash: String,
    candidate: String,
    diff: String,
    rationale: String,
    evidence: Vec<String>,
    status: String,
    created_at: String,
    decided_at: Option<String>,
    applied_at: Option<String>,
}

fn validate_skill_name(skill: &str) -> Result<()> {
    if skill.is_empty()
        || skill.contains('/')
        || skill.contains('\\')
        || skill.contains("..")
        || skill.starts_with('.')
        || skill.chars().any(char::is_control)
    {
        return Err(AppError::Validation(format!(
            "invalid skill name: {skill:?}"
        )));
    }
    Ok(())
}

fn skill_path(home: &Path, skill: &str) -> Result<PathBuf> {
    validate_skill_name(skill)?;
    Ok(home.join("skills").join(skill).join("SKILL.md"))
}

fn installed_skill_names(home: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(home.join("skills")) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || !path.join("SKILL.md").is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if validate_skill_name(&name).is_ok() {
            names.push(name);
        }
    }
    names.sort();
    names
}

fn parse_atx_heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    Some((hashes, title))
}

fn extract_invariants_section(markdown: &str) -> Option<String> {
    let mut active_level: Option<usize> = None;
    let mut body = Vec::new();
    for line in markdown.lines() {
        if let Some((level, title)) = parse_atx_heading(line) {
            if let Some(current_level) = active_level {
                if level <= current_level {
                    break;
                }
            } else if title.eq_ignore_ascii_case("invariants") {
                active_level = Some(level);
                continue;
            }
        }
        if active_level.is_some() {
            body.push(line.trim_end());
        }
    }
    active_level.map(|_| body.join("\n").trim().to_owned())
}

/// Ensures any operator-declared `# Invariants` / `## Invariants` / `### Invariants` section
/// in `base` remains identical in `candidate`.
pub(crate) fn invariants_preserved(base: &str, candidate: &str) -> bool {
    let Some(expected) = extract_invariants_section(base) else {
        return true;
    };
    extract_invariants_section(candidate).as_deref() == Some(expected.as_str())
}

use rushdino_common::skill_format::PLAYBOOK_METADATA_KEYS;

/// Ensures Phase 1 playbook frontmatter metadata (`playbook`, `default_schedule`, `needs`,
/// `preferences`, `read_only`) present on `base` is preserved verbatim in `candidate`.
pub(crate) fn playbook_frontmatter_preserved(skill: &str, base: &str, candidate: &str) -> bool {
    let Ok(base_doc) = rushdino_common::skill_format::parse_installed(skill, base) else {
        return true;
    };
    let has_playbook_meta = base_doc.frontmatter.playbook().is_some()
        || PLAYBOOK_METADATA_KEYS
            .iter()
            .any(|k| base_doc.frontmatter.metadata.contains_key(*k));
    if !has_playbook_meta {
        return true;
    }
    let Ok(cand_doc) = rushdino_common::skill_format::parse_installed(skill, candidate) else {
        return false;
    };
    PLAYBOOK_METADATA_KEYS
        .iter()
        .all(|k| base_doc.frontmatter.metadata.get(*k) == cand_doc.frontmatter.metadata.get(*k))
}

fn playbook_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            slug.push(lower);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "routine-playbook".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn default_schedule_for_routine(cron_expr: Option<&str>, interval_secs: Option<i64>) -> String {
    if let Some(expr) = cron_expr.map(str::trim).filter(|s| !s.is_empty()) {
        return expr.to_owned();
    }
    match interval_secs.unwrap_or(3600) {
        s if s >= 604_800 => "0 9 * * 1".to_owned(),
        s if s >= 86_400 => "0 9 * * *".to_owned(),
        s if s >= 3_600 => {
            let h = (s / 3_600).clamp(1, 23);
            if h == 1 {
                "0 * * * *".to_owned()
            } else {
                format!("0 */{h} * * *")
            }
        }
        s => {
            let mins = (s / 60).clamp(15, 59);
            format!("*/{mins} * * * *")
        }
    }
}

fn yaml_quote(value: &str) -> String {
    serde_json::to_string(value.trim()).unwrap_or_else(|_| "\"\"".to_owned())
}

fn draft_playbook_markdown(slug: &str, name: &str, prompt: &str, schedule: &str) -> String {
    let clean_name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let description = format!(
        "Playbook drafted from recurring routine \"{}\".",
        clean_name.trim()
    );
    let description = if description.chars().count() > 240 {
        format!("{}...", description.chars().take(237).collect::<String>())
    } else {
        description
    };
    format!(
        "---\nname: {slug}\ndescription: {}\nmetadata:\n  playbook: \"true\"\n  default_schedule: {}\n---\n\n# Steps\n\n{}\n",
        yaml_quote(&description),
        yaml_quote(schedule),
        prompt.trim(),
    )
}

#[derive(sqlx::FromRow)]
struct EligibleRoutineRow {
    id: String,
    agent_id: String,
    name: String,
    prompt: String,
    interval_secs: Option<i64>,
    cron_expr: Option<String>,
    completed_runs: i64,
}

struct DraftedPlaybook {
    row: EligibleRoutineRow,
    slug: String,
    candidate: String,
}

async fn draft_eligible_playbooks(pool: &SqlitePool, home: &Path) -> Result<Vec<DraftedPlaybook>> {
    let rows: Vec<EligibleRoutineRow> = sqlx::query_as(
        "SELECT l.id, l.agent_id, l.name, l.prompt, l.interval_secs, l.cron_expr, \
                (SELECT COUNT(*) FROM agent_loop_runs r WHERE r.loop_id = l.id AND r.status = 'completed') AS completed_runs \
         FROM agent_loops l \
         WHERE l.skill_name IS NULL \
           AND l.schedule_kind = 'recurring' \
           AND l.enabled = 1 \
           AND NOT EXISTS (SELECT 1 FROM agent_loop_goals g WHERE g.loop_id = l.id) \
           AND (SELECT COUNT(*) FROM agent_loop_runs r WHERE r.loop_id = l.id AND r.status = 'completed') >= 3 \
         ORDER BY l.created_at ASC \
         LIMIT 20",
    )
    .fetch_all(pool)
    .await?;

    let mut drafted = Vec::new();
    for row in rows {
        if row.prompt.trim().is_empty() {
            continue;
        }
        let slug = playbook_slug(&row.name);
        if rushdino_common::skill_format::validate_name(&slug).is_err() {
            continue;
        }
        if home.join("skills").join(&slug).join("SKILL.md").exists() {
            continue;
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM dream_skill_proposals WHERE skill = ?1 \
               AND status IN ('proposed', 'acknowledged', 'applied', 'dismissed'))",
        )
        .bind(&slug)
        .fetch_one(pool)
        .await?;
        if exists {
            continue;
        }
        let schedule = default_schedule_for_routine(row.cron_expr.as_deref(), row.interval_secs);
        let candidate = draft_playbook_markdown(&slug, &row.name, &row.prompt, &schedule);
        if candidate.len() > MAX_SKILL_BYTES
            || rushdino_common::skill_format::parse_installed(&slug, &candidate).is_err()
            || rushdino_security::validation::screen_agent_output(candidate.as_bytes(), None)
                .is_err()
        {
            continue;
        }
        drafted.push(DraftedPlaybook {
            row,
            slug,
            candidate,
        });
    }
    Ok(drafted)
}

/// Returns true when at least one mature static recurring routine yields a valid, insertable
/// passive playbook skill proposal and `max_operations > 0`.
pub(super) async fn has_ready_playbook_proposals(
    pool: &SqlitePool,
    home: &Path,
    max_operations: usize,
) -> Result<bool> {
    if max_operations == 0 {
        return Ok(false);
    }
    Ok(!draft_eligible_playbooks(pool, home).await?.is_empty())
}

/// Passively proposes `SKILL.md` playbooks from mature static recurring routines (`>= 3`
/// completed runs, no bound skill, no existing proposal/skill, not a goal loop). Zero LLM calls,
/// never auto-applied.
pub(super) async fn propose_playbooks_from_routines(
    pool: &SqlitePool,
    home: &Path,
    dream_id: &str,
    max_operations: usize,
) -> Result<usize> {
    if max_operations == 0 {
        return Ok(0);
    }
    let drafted = draft_eligible_playbooks(pool, home).await?;
    let mut created = 0usize;
    for DraftedPlaybook {
        row,
        slug,
        candidate,
    } in drafted
    {
        if created >= max_operations {
            break;
        }
        let diff = similar::TextDiff::from_lines("", &candidate)
            .unified_diff()
            .header("/dev/null", &format!("b/skills/{slug}/SKILL.md"))
            .to_string();
        let rationale = format!(
            "Drafted passively from recurring routine \"{}\" ({}, agent {}) after {} completed runs.",
            row.name.trim(),
            row.id,
            row.agent_id,
            row.completed_runs
        );
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO dream_skill_proposals \
             (id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) \
             VALUES (?1,?2,?3,'',?4,?5,?6,'[]',0,'proposed',?7)",
        )
        .bind(&id)
        .bind(dream_id)
        .bind(&slug)
        .bind(&candidate)
        .bind(&diff)
        .bind(&rationale)
        .bind(&now)
        .execute(pool)
        .await?
        .rows_affected();
        if inserted > 0 {
            created += 1;
        }
    }
    Ok(created)
}

async fn evidence(
    pool: &SqlitePool,
    skill: &str,
    max_content: usize,
) -> Result<Vec<rushdino_agent::observations::Observation>> {
    // Legacy proposals with only textual mentions may stay available for manual
    // review, but cannot block independently observed failures forever.
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM dream_skill_proposals p WHERE skill=?1 AND status='proposed'
           AND NOT EXISTS (SELECT 1 FROM dream_proposal_events e WHERE e.proposal_id=p.id AND e.status='unverified'
               AND (SELECT count(DISTINCT t.task_id) FROM dream_tasks t JOIN json_each(t.trace_ids) j
                    JOIN dream_exposures x ON x.trace_id=j.value AND x.agent_id=t.agent_id AND x.kind='skill' AND x.subject=p.skill
                    JOIN json_each(t.observation_ids) o JOIN shareable_observations s ON s.id=o.value
                    WHERE t.agent_id=COALESCE((SELECT id FROM bots WHERE is_main=1), 'main') AND s.sequence>p.through_sequence AND (t.feedback='correction' OR t.status='failed'))>=2))",
    )
    .bind(skill)
    .fetch_one(pool)
    .await?;
    if pending {
        return Ok(Vec::new());
    }
    let after: i64 = sqlx::query_scalar(
        "SELECT COALESCE((SELECT through_sequence FROM dream_skill_checkpoints WHERE skill=?1), 0)",
    )
    .bind(skill)
    .fetch_one(pool)
    .await?;
    let needle = format!("skill:{}", skill.to_lowercase());
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM shareable_observations o \
         WHERE sequence>?1 AND provenance IN ('user','system') \
           AND (instr(lower(content),?2)>0 OR (o.kind IN ('correction','trace') AND EXISTS ( \
             SELECT 1 FROM dream_exposures x JOIN dream_tasks t ON x.agent_id=t.agent_id \
             JOIN json_each(t.trace_ids) j ON j.value=x.trace_id JOIN json_each(t.observation_ids) e ON e.value=o.id \
             WHERE x.kind='skill' AND x.subject=?4 AND (t.feedback='correction' OR t.status='failed')))) \
           AND length(CAST(content AS BLOB))<=?3 \
           AND NOT EXISTS (SELECT 1 FROM dream_skill_skipped_observations skip \
                           WHERE skip.skill=?4 AND skip.observation_id=o.id \
                             AND skip.reason='not shareable across bots') \
         ORDER BY sequence LIMIT 20",
    )
    .bind(after)
    .bind(&needle)
    .bind(i64::try_from(max_content).unwrap_or(i64::MAX))
    .bind(skill)
    .fetch_all(pool)
    .await?;
    ObservationStore::new(Arc::new(pool.clone()))
        .by_ids(&ids)
        .await
}

struct Input {
    base: String,
    lines: Vec<String>,
    observations: Vec<rushdino_agent::observations::Observation>,
    max_content: usize,
}

fn skill_base(
    home: &Path,
    skill: &str,
    budget: u64,
    instructions: &str,
) -> Option<(String, usize)> {
    let base = String::from_utf8(super::versions::read_image(home, skill).ok()?).ok()?;
    if base.len() > MAX_SKILL_BYTES
        || rushdino_common::skill_format::parse_installed(skill, &base).is_err()
    {
        return None;
    }
    let available = budget.saturating_sub((instructions.len() + base.len() + 2_000) as u64);
    // The longest label in a 20-item batch is "[o20] ".
    let max_content = usize::try_from(available / 2)
        .unwrap_or(usize::MAX)
        .checked_sub(6)?;
    Some((base, max_content))
}

fn input(
    base: String,
    observations: Vec<rushdino_agent::observations::Observation>,
    budget: u64,
    max_content: usize,
    instructions: &str,
) -> Option<Input> {
    let mut bytes = instructions.len() + base.len() + 2_000;
    let mut lines = Vec::new();
    let mut selected = Vec::new();
    for observation in observations {
        let line = format!("[o{}] {}", lines.len() + 1, observation.content);
        if bytes.saturating_add(line.len()) as u64 > budget {
            break;
        }
        bytes += line.len();
        lines.push(line);
        selected.push(observation);
    }
    if lines.len() < 2 {
        return None;
    }
    Some(Input {
        base,
        lines,
        observations: selected,
        max_content,
    })
}

/// A restored skill or increased budget makes previously deferred evidence eligible again.
pub(super) async fn has_ready(
    pool: &SqlitePool,
    home: &Path,
    budget: u64,
    max_operations: usize,
) -> Result<bool> {
    if max_operations == 0 {
        return Ok(false);
    }
    for skill in installed_skill_names(home) {
        let instructions = instructions_for(&skill);
        let Some((base, max_content)) = skill_base(home, &skill, budget, &instructions) else {
            continue;
        };
        if input(
            base,
            evidence(pool, &skill, max_content).await?,
            budget,
            max_content,
            &instructions,
        )
        .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) struct Proposer<'a> {
    pub pool: &'a Arc<SqlitePool>,
    pub home: &'a Path,
    pub routes: &'a super::routing::DreamRoutes<'a>,
    pub provider: &'a Provider,
    pub model: &'a str,
    pub dream_id: &'a str,
    pub budget: u64,
    pub max_operations: usize,
}

impl Proposer<'_> {
    /// A skill proposal is visible across the install. Only a peer's reviewed
    /// wording can cross from its own provider to the shared skill editor.
    async fn shared_evidence(
        &self,
        skill: &str,
        max_content: usize,
    ) -> Result<Vec<rushdino_agent::observations::Observation>> {
        let observations = evidence(self.pool, skill, max_content).await?;
        if observations.len() < 2 {
            return Ok(Vec::new());
        }
        let mut shared = Vec::new();
        let main_id = rushdino_common::bot_identity::main_id(self.pool).await?;
        for mut observation in observations {
            let owner = super::routing::observation_owner(self.pool, &observation).await?;
            if owner.as_deref() == Some(main_id.as_str()) {
                shared.push(observation);
                continue;
            }
            if let Some(owner) = owner {
                let ids = std::slice::from_ref(&observation.id);
                if let Some(wording) = super::team_nominations::sources(self.pool, ids).await? {
                    observation.content = wording.join("\n");
                    shared.push(observation);
                    continue;
                }
                // This is an extracted observation explicitly about the named skill.
                // Ask its owner whether the exact statement can be shared as written.
                let Ok(route) = self.routes.get(&owner) else {
                    break;
                };
                let judged = route
                    .judge
                    .team_nomination_chance(
                        &observation.content,
                        std::slice::from_ref(&observation.content),
                    )
                    .await;
                let Ok(chance) = judged else { break };
                if chance >= 0.5 {
                    shared.push(observation);
                    continue;
                }
            }
            sqlx::query("INSERT OR REPLACE INTO dream_skill_skipped_observations \
                (skill, observation_id, reason, created_at) VALUES (?1,?2,'not shareable across bots',?3)")
                .bind(skill).bind(&observation.id).bind(Utc::now().to_rfc3339())
                .execute(self.pool.as_ref()).await?;
        }
        Ok(shared)
    }

    /// Proposals use scoped evidence and do not change the installed skill.
    pub(super) async fn run(&self) -> Result<()> {
        let Self {
            pool,
            home,
            routes: _,
            provider,
            model,
            dream_id,
            budget,
            max_operations,
        } = *self;
        let mut remaining_budget = budget;
        for skill in installed_skill_names(home) {
            let run = runs::get(pool, dream_id).await?;
            if usize::try_from(run.operations).unwrap_or(usize::MAX) >= max_operations
                || remaining_budget == 0
            {
                break;
            }
            let instructions = instructions_for(&skill);
            let Some((base, max_content)) =
                skill_base(home, &skill, remaining_budget, &instructions)
            else {
                continue;
            };
            let spent_before = runs::spent(pool, dream_id).await?;
            let public = self.shared_evidence(&skill, max_content).await?;
            remaining_budget = remaining_budget.saturating_sub(
                runs::spent(pool, dream_id)
                    .await?
                    .saturating_sub(spent_before),
            );
            let Some(Input {
                base,
                lines,
                observations,
                max_content,
            }) = input(base, public, remaining_budget, max_content, &instructions)
            else {
                continue;
            };
            // Describe the available simulation only for evidence it can exercise.
            // The model remains free to decline or propose a different procedure.
            let hint = if observations
                .iter()
                .any(|o| super::behavior::freshness_evidence(&o.content))
            {
                include_str!("../../catalog/prompts/jobs/dreaming/skill-proposal-hint.md")
            } else {
                ""
            };
            let hint = if lines.iter().map(String::len).sum::<usize>()
                + base.len()
                + instructions.len()
                + hint.len()
                + 2000
                > remaining_budget as usize
            {
                ""
            } else {
                hint
            };
            let request = ChatRequest {
                messages: vec![
                    Message::new(Uuid::new_v4().to_string(), Role::System, &instructions),
                    Message::new(
                        Uuid::new_v4().to_string(),
                        Role::User,
                        format!(
                            include_str!(
                                "../../catalog/prompts/jobs/dreaming/skill-proposal-user.md"
                            ),
                            lines.join("\n"),
                            hint = hint,
                            base = base
                        ),
                    ),
                ],
                tools: None,
                temperature: Some(0.0),
                max_tokens: Some(2_000),
                model: Some(model.to_owned()),
                thinking_level: Some(ThinkingLevel::Off),
                prompt_cache_key: None,
                system_layers: None,
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            };
            let id = Uuid::new_v4().to_string();
            let source_ids: Vec<_> = observations.iter().map(|o| o.id.clone()).collect();
            let attempt = Attempt {
                id: &id,
                dream: dream_id,
                skill: &skill,
                base: &base,
                sources: &source_ids,
            };
            let result = super::telemetry::with_proposal(
                &id,
                super::telemetry::chat(provider, request, "skill_proposals", None),
            )
            .await;
            let response = match result {
                Ok(response) => response,
                Err(error) => {
                    attempt
                        .failed(pool, "Proposal provider failed", None)
                        .await?;
                    return Err(error);
                }
            };
            let mut accounting = lines.clone();
            accounting.push(base.clone());
            accounting.push(hint.to_owned());
            accounting.push(instructions.clone());
            let tokens = super::gather::tokens_of(&response, &accounting);
            remaining_budget = remaining_budget.saturating_sub(tokens);
            let mut usage_tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            runs::count_operations(
                &mut usage_tx,
                dream_id,
                0,
                i64::try_from(tokens).unwrap_or(i64::MAX),
            )
            .await?;
            usage_tx.commit().await?;
            let value = serde_json::from_str::<serde_json::Value>(
                super::embedded_json(&response.content).unwrap_or(&response.content),
            );
            let decline = value
                .as_ref()
                .is_ok_and(|v| v.as_object().is_some_and(|o| o.is_empty()));
            let draft: Draft = match value.and_then(serde_json::from_value) {
                Ok(draft) => draft,
                Err(_) => {
                    attempt
                        .failed(pool, "Malformed proposal JSON", Some(&response.content))
                        .await?;
                    return Err(AppError::Agent("invalid skill proposal JSON".into()));
                }
            };
            let mut evidence: Vec<_> = draft
                .evidence
                .iter()
                .filter_map(|s| {
                    s.strip_prefix('o')?
                        .parse::<usize>()
                        .ok()?
                        .checked_sub(1)
                        .and_then(|i| observations.get(i))
                })
                .map(|o| o.id.clone())
                .collect();
            evidence.sort();
            evidence.dedup();
            let valid = evidence.len() >= 2
                && !draft.rationale.trim().is_empty()
                && draft.rationale.len() <= 4_000
                && draft.candidate.len() <= MAX_SKILL_BYTES
                && draft.candidate != base
                && rushdino_common::skill_format::parse_installed(&skill, &draft.candidate).is_ok()
                && invariants_preserved(&base, &draft.candidate)
                && playbook_frontmatter_preserved(&skill, &base, &draft.candidate);
            let safe = [&base, &draft.candidate, &draft.rationale].iter().all(|v| {
                rushdino_security::validation::screen_agent_output(v.as_bytes(), None).is_ok()
            });
            if !decline && (!valid || !safe) {
                let mut tx = pool.begin().await?;
                attempt
                    .store(
                        &mut tx,
                        &draft,
                        &source_ids,
                        "invalid",
                        "Invalid skill format, sources, safety check or invariants",
                        !safe || draft.candidate.len() > MAX_SKILL_BYTES,
                    )
                    .await?;
                tx.commit().await?;
                return Err(AppError::Agent(
                    "skill proposal is incomplete, violates invariants, or is invalid".into(),
                ));
            }
            let through = observations.iter().map(|o| o.sequence).max().unwrap_or(0);
            let needle = format!("skill:{}", skill.to_lowercase());
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            sqlx::query(
                "INSERT OR IGNORE INTO dream_skill_skipped_observations \
                 (skill,observation_id,reason,created_at) \
                 SELECT ?1,id,'exceeds the per-observation proposal limit',?2 \
                 FROM observations \
                 WHERE sequence > COALESCE((SELECT through_sequence FROM dream_skill_checkpoints WHERE skill=?1),0) \
                   AND sequence<=?3 AND provenance IN ('user','system') \
                   AND instr(lower(content),?5)>0 \
                   AND length(CAST(content AS BLOB))>?4",
            )
            .bind(&skill)
            .bind(Utc::now().to_rfc3339())
            .bind(through)
            .bind(i64::try_from(max_content).unwrap_or(i64::MAX))
            .bind(&needle)
            .execute(&mut *tx)
            .await?;
            let mut inserted = 0;
            if valid {
                sqlx::query("UPDATE dream_skill_proposals SET status='dismissed',decided_at=?2 WHERE skill=?1 AND status='proposed' AND through_sequence<?3
                    AND (SELECT status FROM dream_proposal_events WHERE proposal_id=dream_skill_proposals.id ORDER BY id DESC LIMIT 1)='unverified'")
                    .bind(&skill).bind(Utc::now().to_rfc3339()).bind(through).execute(&mut *tx).await?;
                let diff = attempt
                    .store(
                        &mut tx,
                        &draft,
                        &evidence,
                        "proposed",
                        &draft.rationale,
                        false,
                    )
                    .await?;
                inserted = sqlx::query(
                    "INSERT OR IGNORE INTO dream_skill_proposals \
                     (id,dream_id,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'proposed',?10)",
                )
                .bind(&id)
                .bind(dream_id)
                .bind(&skill)
                .bind(sha256_hex(base.as_bytes()))
                .bind(&draft.candidate)
                .bind(diff)
                .bind(&draft.rationale)
                .bind(serde_json::to_string(&evidence).unwrap())
                .bind(through)
                .bind(Utc::now().to_rfc3339())
                .execute(&mut *tx)
                .await?
                .rows_affected() as i64;
                if inserted == 0 {
                    super::learning::event(
                        &mut tx,
                        &id,
                        dream_id,
                        "superseded",
                        "Another proposal is pending",
                        &serde_json::json!({}),
                    )
                    .await?;
                }
            } else {
                attempt
                    .store(
                        &mut tx,
                        &draft,
                        &source_ids,
                        "declined",
                        "No change supported by the evidence",
                        !safe,
                    )
                    .await?;
            }
            sqlx::query(
                "INSERT INTO dream_skill_checkpoints (skill,through_sequence) VALUES (?1,?2) \
                 ON CONFLICT(skill) DO UPDATE SET through_sequence=excluded.through_sequence",
            )
            .bind(&skill)
            .bind(through)
            .execute(&mut *tx)
            .await?;
            runs::count_operations(&mut tx, dream_id, inserted, 0).await?;
            tx.commit().await?;
        }
        Ok(())
    }
}

fn map(row: &sqlx::sqlite::SqliteRow) -> Result<SkillProposal> {
    let evidence: String = row.try_get("evidence_json")?;
    Ok(SkillProposal {
        id: row.try_get("id")?,
        dream_id: row.try_get("dream_id")?,
        skill: row.try_get("skill")?,
        base_hash: row.try_get("base_hash")?,
        candidate: row.try_get("candidate")?,
        diff: row.try_get("diff")?,
        rationale: row.try_get("rationale")?,
        evidence: serde_json::from_str(&evidence).map_err(|e| AppError::Agent(e.to_string()))?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
        decided_at: row.try_get("decided_at")?,
        applied_at: row.try_get("applied_at")?,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillProposalView {
    #[serde(flatten)]
    proposal: SkillProposal,
    observations: Vec<rushdino_agent::observations::Observation>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillProposalList {
    proposals: Vec<SkillProposalView>,
    skipped_observations: Vec<rushdino_agent::observations::Observation>,
}

pub async fn list(pool: &SqlitePool) -> Result<SkillProposalList> {
    let rows =
        sqlx::query("SELECT * FROM dream_skill_proposals ORDER BY created_at DESC LIMIT 100")
            .fetch_all(pool)
            .await?;
    let store = ObservationStore::new(Arc::new(pool.clone()));
    let mut proposals = Vec::with_capacity(rows.len());
    for row in rows {
        let proposal = map(&row)?;
        let observations = store.by_ids(&proposal.evidence).await?;
        proposals.push(SkillProposalView {
            proposal,
            observations,
        });
    }
    let skipped: Vec<String> = sqlx::query_scalar(
        "SELECT observation_id FROM dream_skill_skipped_observations ORDER BY created_at DESC LIMIT 100",
    )
    .fetch_all(pool)
    .await?;
    Ok(SkillProposalList {
        proposals,
        skipped_observations: store.by_ids(&skipped).await?,
    })
}

/// Records review only; acknowledgement requires the reviewed base still to match.
pub async fn decide(
    pool: &SqlitePool,
    home: &Path,
    id: &str,
    decision: &str,
) -> Result<SkillProposal> {
    if !matches!(decision, "acknowledged" | "dismissed") {
        return Err(AppError::Validation(
            "decision must be acknowledged or dismissed".into(),
        ));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query("SELECT * FROM dream_skill_proposals WHERE id=?1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("skill proposal".into()))?;
    let proposal = map(&row)?;
    let transitioning: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dream_skill_versions WHERE proposal_id=?1 AND state='activating')")
        .bind(id).fetch_one(&mut *tx).await?;
    if transitioning || proposal.status != "proposed" {
        return Err(AppError::Conflict("skill proposal already decided".into()));
    }
    if decision == "acknowledged" {
        if proposal.base_hash.is_empty() {
            if skill_path(home, &proposal.skill)?.exists() {
                return Err(AppError::Conflict("skill already exists on disk".into()));
            }
        } else {
            let current = tokio::fs::read(skill_path(home, &proposal.skill)?)
                .await
                .map_err(|_| AppError::Conflict("skill base is unavailable".into()))?;
            if sha256_hex(&current) != proposal.base_hash {
                return Err(AppError::Conflict(
                    "skill base changed since proposal".into(),
                ));
            }
        }
    }
    sqlx::query("UPDATE dream_skill_proposals SET status=?2,decided_at=?3 WHERE id=?1")
        .bind(id)
        .bind(decision)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
    if decision == "dismissed" {
        let target_scope = format!("skill:{}", proposal.skill);
        sim::record_in(
            &mut tx,
            &NewSimEntry {
                dream_id: Some(&proposal.dream_id),
                change_id: None,
                proposal_id: Some(id),
                record_id: None,
                issue_key: &target_scope,
                target_scope: &target_scope,
                target_model: "operator",
                edit_diff: &proposal.diff,
                rationale: &proposal.rationale,
                predicted_effect: "dismissed skill proposal",
                status: "rejected",
            },
        )
        .await?;
    }
    let row = sqlx::query("SELECT * FROM dream_skill_proposals WHERE id=?1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let decided = map(&row)?;
    tx.commit().await?;
    Ok(decided)
}

/// Applies a proposed or acknowledged skill proposal atomically to `<home>/skills/<skill>/SKILL.md`
/// after verifying `base_hash`, skill format, and Invariants preservation.
pub async fn apply(pool: &SqlitePool, home: &Path, id: &str) -> Result<SkillProposal> {
    super::versions::activate(pool, home, id).await?;
    let row = sqlx::query("SELECT * FROM dream_skill_proposals WHERE id=?1")
        .bind(id)
        .fetch_one(pool)
        .await?;
    map(&row)
}

struct Attempt<'a> {
    id: &'a str,
    dream: &'a str,
    skill: &'a str,
    base: &'a str,
    sources: &'a [String],
}

impl Attempt<'_> {
    async fn failed(&self, pool: &SqlitePool, reason: &str, raw: Option<&str>) -> Result<()> {
        let mut tx = pool.begin().await?;
        let draft = Draft {
            candidate: raw.unwrap_or_default().to_owned(),
            ..Default::default()
        };
        self.store(&mut tx, &draft, self.sources, "invalid", reason, true)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn store(
        &self,
        conn: &mut sqlx::SqliteConnection,
        draft: &Draft,
        evidence: &[String],
        status: &str,
        reason: &str,
        redacted: bool,
    ) -> Result<String> {
        let candidate =
            (!redacted && !draft.candidate.is_empty()).then_some(draft.candidate.as_str());
        let diff = candidate.map(|text| {
            similar::TextDiff::from_lines(self.base, text)
                .unified_diff()
                .header(
                    &format!("a/skills/{}/SKILL.md", self.skill),
                    &format!("b/skills/{}/SKILL.md", self.skill),
                )
                .to_string()
        });
        sqlx::query("INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,diff,evidence_json,created_at,redacted,automatic)
            VALUES(?1,?2,'skill',?3,?4,?5,?6,?7,?8,?9,?10)")
            .bind(self.id).bind(self.dream).bind(self.skill).bind((!redacted).then_some(self.base))
            .bind(candidate).bind(&diff).bind(serde_json::json!(evidence).to_string()).bind(Utc::now().to_rfc3339()).bind(redacted).bind(status=="proposed")
            .execute(&mut *conn).await?;
        super::learning::event(conn,self.id,self.dream,status,reason,&serde_json::json!({
            "baseHash":sha256_hex(self.base.as_bytes()),"candidateHash":sha256_hex(draft.candidate.as_bytes()),
            "sourceCount": self.sources.len(), "schemaVersion":1
        })).await?;
        Ok(diff.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playbook_frontmatter_preservation_checks_all_playbook_keys() {
        let base = "---\nname: morning-brief\ndescription: Daily brief.\nmetadata:\n  playbook: \"true\"\n  default_schedule: \"0 9 * * 1-5\"\n  needs: \"github\"\n  read_only: \"true\"\n---\n\n# Steps\n\nCheck PRs.\n";
        let kept = "---\nname: morning-brief\ndescription: Updated brief.\nmetadata:\n  playbook: \"true\"\n  default_schedule: \"0 9 * * 1-5\"\n  needs: \"github\"\n  read_only: \"true\"\n---\n\n# Steps\n\nCheck PRs and CI.\n";
        let stripped = "---\nname: morning-brief\ndescription: Updated brief.\nmetadata:\n  playbook: \"true\"\n---\n\n# Steps\n\nCheck PRs.\n";
        assert!(playbook_frontmatter_preserved("morning-brief", base, kept));
        assert!(!playbook_frontmatter_preserved(
            "morning-brief",
            base,
            stripped
        ));
    }

    #[tokio::test]
    async fn passive_playbook_proposals_gate_eligibility_and_deduplicate() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let now = Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('d1','manual','running',?1)")
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO agent_loops(id,agent_id,name,prompt,schedule_kind,interval_secs,enabled,next_run_at,created_at,updated_at) \
             VALUES ('l-mature','main','Weekly Sync','Review weekly progress.','recurring',86400,1,?1,?1,?1), \
                    ('l-goal','main','One Goal','Finish migration.','recurring',3600,1,?1,?1,?1), \
                    ('l-young','main','Young Check','Too few runs.','recurring',3600,1,?1,?1,?1), \
                    ('l-once','main','One Shot','Single check.','once',NULL,1,?1,?1,?1), \
                    ('l-bound','main','Already Playbook','Has skill.','recurring',3600,1,?1,?1,?1)",
        )
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_loop_goals(loop_id,desired_outcome,completion_criteria,current_state,next_step,goal_status,checks_done,max_checks,expires_at,updated_at) \
             VALUES ('l-goal','Done','CI green','pending','check','active',0,5,NULL,?1)",
        )
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE agent_loops SET skill_name = 'existing' WHERE id = 'l-bound'")
            .execute(&pool)
            .await
            .unwrap();
        for i in 0..3 {
            sqlx::query(
                "INSERT INTO agent_loop_runs(id,loop_id,agent_id,status,started_at) VALUES(?1,'l-goal','main','completed',?2)",
            )
            .bind(format!("r-g-{i}"))
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO agent_loop_runs(id,loop_id,agent_id,status,started_at) VALUES(?1,'l-mature','main','completed',?2)",
            )
            .bind(format!("r-m-{i}"))
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO agent_loop_runs(id,loop_id,agent_id,status,started_at) VALUES(?1,'l-once','main','completed',?2)",
            )
            .bind(format!("r-o-{i}"))
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO agent_loop_runs(id,loop_id,agent_id,status,started_at) VALUES(?1,'l-bound','main','completed',?2)",
            )
            .bind(format!("r-b-{i}"))
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO agent_loop_runs(id,loop_id,agent_id,status,started_at) VALUES('r-y-1','l-young','main','completed',?1),('r-y-2','l-young','main','completed',?1)",
        )
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        // max_operations == 0 suppresses passive playbook proposals completely.
        assert!(!has_ready_playbook_proposals(&pool, home.path(), 0)
            .await
            .unwrap());
        assert_eq!(
            propose_playbooks_from_routines(&pool, home.path(), "d1", 0)
                .await
                .unwrap(),
            0
        );

        assert!(has_ready_playbook_proposals(&pool, home.path(), 5)
            .await
            .unwrap());
        let created = propose_playbooks_from_routines(&pool, home.path(), "d1", 5)
            .await
            .unwrap();
        assert_eq!(created, 1);

        let list = list(&pool).await.unwrap();
        assert_eq!(list.proposals.len(), 1);
        let prop = &list.proposals[0].proposal;
        assert_eq!(prop.skill, "weekly-sync");
        assert_eq!(prop.base_hash, "");
        assert_eq!(prop.status, "proposed");
        assert!(prop.rationale.contains("l-mature"));
        assert!(prop.rationale.contains("agent main"));
        let parsed =
            rushdino_common::skill_format::parse_installed("weekly-sync", &prop.candidate).unwrap();
        let meta = parsed.frontmatter.playbook().unwrap();
        assert_eq!(meta.default_schedule.as_deref(), Some("0 9 * * *"));

        // Second pass skips existing proposal cleanly.
        assert!(!has_ready_playbook_proposals(&pool, home.path(), 5)
            .await
            .unwrap());
        assert_eq!(
            propose_playbooks_from_routines(&pool, home.path(), "d1", 5)
                .await
                .unwrap(),
            0
        );

        // Oversized (>32 KB) routine prompt is ignored by both `has_ready_playbook_proposals`
        // and `propose_playbooks_from_routines` so idle dreaming cannot loop forever.
        let huge_prompt = "x".repeat(MAX_SKILL_BYTES + 100);
        sqlx::query(
            "INSERT INTO agent_loops(id,agent_id,name,prompt,schedule_kind,interval_secs,enabled,next_run_at,created_at,updated_at) \
             VALUES ('l-huge','main','Huge Routine',?1,'recurring',14400,1,?2,?2,?2)",
        )
        .bind(&huge_prompt)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
        for i in 0..3 {
            sqlx::query(
                "INSERT INTO agent_loop_runs(id,loop_id,agent_id,status,started_at) VALUES(?1,'l-huge','main','completed',?2)",
            )
            .bind(format!("r-h-{i}"))
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
        }
        assert!(!has_ready_playbook_proposals(&pool, home.path(), 5)
            .await
            .unwrap());
        assert_eq!(
            propose_playbooks_from_routines(&pool, home.path(), "d1", 5)
                .await
                .unwrap(),
            0
        );
    }

    #[test]
    fn default_schedule_preserves_weekly_daily_multi_hour_and_minute_cadences() {
        assert_eq!(
            default_schedule_for_routine(Some("30 8 * * 1-5"), Some(3600)),
            "30 8 * * 1-5"
        );
        assert_eq!(
            default_schedule_for_routine(None, Some(604_800)),
            "0 9 * * 1"
        );
        assert_eq!(
            default_schedule_for_routine(None, Some(86_400)),
            "0 9 * * *"
        );
        assert_eq!(
            default_schedule_for_routine(None, Some(14_400)),
            "0 */4 * * *"
        );
        assert_eq!(default_schedule_for_routine(None, Some(3_600)), "0 * * * *");
        assert_eq!(
            default_schedule_for_routine(None, Some(1_800)),
            "*/30 * * * *"
        );
    }
}
