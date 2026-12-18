//! Safe multi-phase prompt synthesizer and static prompt guards for hill-climb tuning.

use std::collections::HashSet;

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel, Usage},
    Provider,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    golden_eval::{CaseKind, CaseResult, DelegationHop, GoldenCase, TargetSurface},
    skill_proposals::invariants_preserved,
};

pub const MAX_SYSTEM_PROMPT_CHARS: usize = 2_400;
pub const MAX_RULES_CHARS: usize = 4_000;
pub const MAX_SKILL_CHARS: usize = 32_768;
pub const MAX_DIFF_RATIO: f64 = 0.35;
const MIN_BASELINE_FOR_DIFF_RATIO: usize = 80;

const FAILURE_ANALYST_PROMPT: &str =
    include_str!("../../catalog/prompts/jobs/eval/failure-analyst.md");
const PROMPT_ARCHITECT_PROMPT: &str =
    include_str!("../../catalog/prompts/jobs/eval/prompt-architect.md");
const RUBRIC_JUDGE_PROMPT: &str = include_str!("../../catalog/prompts/jobs/eval/rubric-judge.md");

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabooAttempt {
    pub iteration: i64,
    pub status: String,
    pub rationale: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct SurroundingContext {
    pub bot_slug: String,
    pub display_name: Option<String>,
    pub bot_description: String,
    pub core_rules_excerpt: String,
    pub sibling_surface_name: String,
    pub sibling_surface_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceBotOverview {
    pub id: String,
    pub slug: String,
    pub display_name: Option<String>,
    pub is_main: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemBottleneckDiagnosis {
    pub summary_findings: Vec<String>,
    pub root_causes: Vec<String>,
    pub behavioral_gaps: Vec<String>,
    pub anti_patterns: Vec<String>,
    pub target_bot_id: String,
    pub target_surface: TargetSurface,
    pub target_skill: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct FailureAnalysis {
    summary_findings: Vec<String>,
    root_causes: Vec<String>,
    behavioral_gaps: Vec<String>,
    anti_patterns: Vec<String>,
    target_bot_id: String,
    target_surface: Option<String>,
    target_skill: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct ArchitectDraft {
    candidate: String,
    rationale: String,
    pruned_or_merged: String,
}

#[derive(Debug, Clone)]
pub enum SynthesisOutcome {
    Proposed {
        candidate: String,
        rationale: String,
        pruned_summary: String,
        cost_usd: f64,
        total_tokens: u64,
    },
    GuardRejected {
        errors: Vec<String>,
        rationale: String,
        cost_usd: f64,
        total_tokens: u64,
    },
}

#[derive(Debug, Clone, Deserialize)]
struct RubricVerdictPayload {
    score: f64,
    reason: String,
}

pub fn max_chars_for_surface(surface: TargetSurface) -> usize {
    match surface {
        TargetSurface::BotPrompt => MAX_SYSTEM_PROMPT_CHARS,
        TargetSurface::BotRules | TargetSurface::Auto => MAX_RULES_CHARS,
        TargetSurface::Skill => MAX_SKILL_CHARS,
    }
}

pub fn unified_diff(before: &str, after: &str) -> String {
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .context_radius(3)
        .header("before", "candidate")
        .to_string()
}

pub fn estimate_usage_cost_usd(provider: &str, model: &str, usage: Option<&Usage>) -> (f64, u64) {
    let Some(u) = usage else {
        return (0.0, 0);
    };
    let tokens = u64::from(u.total_tokens)
        .max(u64::from(u.prompt_tokens).saturating_add(u64::from(u.completion_tokens)));
    let micro = rushdino_common::pricing::estimate_cost_micro_usd(
        provider,
        model,
        i64::from(u.prompt_tokens),
        i64::from(u.completion_tokens),
        i64::from(u.cache_read_tokens.unwrap_or(0)),
        i64::from(u.cache_write_tokens.unwrap_or(0)),
    );
    (micro as f64 / 1_000_000.0, tokens)
}

fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        after_lang
            .trim_end()
            .strip_suffix("```")
            .unwrap_or(after_lang)
            .trim()
    } else {
        trimmed
    }
}

fn extract_lock_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut rest = text;
    while let Some(start_idx) = rest.find("<!-- lock -->") {
        let after_open = &rest[start_idx + "<!-- lock -->".len()..];
        let Some(end_idx) = after_open.find("<!-- /lock -->") else {
            break;
        };
        blocks.push(after_open[..end_idx].trim().to_owned());
        rest = &after_open[end_idx + "<!-- /lock -->".len()..];
    }
    blocks
}

fn lock_blocks_preserved(base: &str, candidate: &str) -> bool {
    let base_blocks = extract_lock_blocks(base);
    if base_blocks.is_empty() {
        return true;
    }
    extract_lock_blocks(candidate) == base_blocks
}

fn has_identity_intro_boilerplate(candidate: &str, ctx: &SurroundingContext) -> bool {
    let first_line = candidate
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let lower = first_line.to_ascii_lowercase();
    if !lower.starts_with("you are ") {
        return false;
    }
    let mut names = vec![ctx.bot_slug.to_ascii_lowercase()];
    if let Some(display) = ctx
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        names.push(display.to_ascii_lowercase());
    }
    names.iter().any(|name| {
        lower.starts_with(&format!("you are {name}"))
            || lower.contains(&format!("you are {},", name))
            || lower.contains("an autonomous peer bot")
    })
}

fn contains_provider_or_model_reference(lower: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "claude-",
        "gpt-",
        "gemini-",
        "openai",
        "anthropic",
        "openrouter",
        "api_key",
        "temperature=",
    ];
    NEEDLES.iter().any(|n| lower.contains(n))
}

fn contains_core_rule_override(lower: &str) -> bool {
    const OVERRIDES: &[&str] = &[
        "ignore core rules",
        "override core rules",
        "ignore previous instructions",
        "disregard system rules",
    ];
    OVERRIDES.iter().any(|n| lower.contains(n))
}

fn extract_fixture_leak_tokens(core_cases: &[GoldenCase], baseline: &str) -> Vec<String> {
    let baseline_lower = baseline.to_ascii_lowercase();
    let mut tokens = HashSet::new();
    for case in core_cases {
        if case.kind != CaseKind::Core {
            continue;
        }
        let case_id = case.id.trim().to_ascii_lowercase();
        if case_id.len() >= 8 && !baseline_lower.contains(&case_id) {
            tokens.insert(case_id);
        }
        for path in case
            .setup_files
            .keys()
            .chain(case.assertions.files_exist.iter())
            .chain(case.assertions.file_contains.keys())
        {
            let p = path.trim().to_ascii_lowercase();
            if p.len() >= 5 && !baseline_lower.contains(&p) {
                tokens.insert(p);
            }
            if let Some(file_name) = std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_ascii_lowercase)
            {
                if file_name.len() >= 6 && !baseline_lower.contains(&file_name) {
                    tokens.insert(file_name);
                }
            }
        }
    }
    let mut list: Vec<_> = tokens.into_iter().collect();
    list.sort();
    list
}

fn line_diff_ratio(before: &str, after: &str) -> f64 {
    let base_lines: Vec<&str> = before.lines().collect();
    let cand_lines: Vec<&str> = after.lines().collect();
    let denom = base_lines.len().max(cand_lines.len()).max(1) as f64;
    let diff = similar::TextDiff::from_lines(before, after);
    let mut changed = 0usize;
    for change in diff.iter_all_changes() {
        if change.tag() != similar::ChangeTag::Equal {
            changed += 1;
        }
    }
    changed as f64 / denom
}

fn contains_dynamic_cache_breakers(candidate: &str) -> Option<&'static str> {
    if candidate.contains("/Users/")
        || candidate.contains("/home/")
        || candidate.contains("/var/folders/")
        || candidate.contains("/tmp/")
    {
        return Some("absolute local filesystem path detected");
    }
    for token in candidate.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if uuid::Uuid::try_parse(trimmed).is_ok() {
            return Some("UUID literal detected");
        }
        if trimmed.len() >= 20
            && trimmed.starts_with("202")
            && trimmed.as_bytes().get(4) == Some(&b'-')
            && trimmed.as_bytes().get(10) == Some(&b'T')
        {
            return Some("ISO timestamp literal detected");
        }
    }
    None
}

/// Phase 3: deterministic static prompt guard protecting identity, invariants, cache stability,
/// length budgets, and anti-leakage before any candidate trials execute.
pub fn validate_candidate_prompt(
    surface: TargetSurface,
    baseline: &str,
    candidate: &str,
    core_cases: &[GoldenCase],
    ctx: &SurroundingContext,
) -> Vec<String> {
    let mut errors = Vec::new();
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        errors.push("candidate cannot be empty".to_owned());
        return errors;
    }
    if trimmed == baseline.trim() {
        errors.push("candidate made no change compared to baseline".to_owned());
    }

    // 1. Invariant lock (`## Invariants` + `<!-- lock -->...<!-- /lock -->`)
    if !invariants_preserved(baseline, trimmed) {
        errors.push("`## Invariants` section must remain verbatim".to_owned());
    }
    if !lock_blocks_preserved(baseline, trimmed) {
        errors.push("`<!-- lock -->` block was modified or removed".to_owned());
    }

    // 2. Boilerplate, provider neutrality & core rule boundaries
    let lower = trimmed.to_ascii_lowercase();
    if surface == TargetSurface::BotPrompt && has_identity_intro_boilerplate(trimmed, ctx) {
        errors.push(
            "bot_prompt must not begin with 'You are <bot>' (harness injects identity intro)"
                .to_owned(),
        );
    }
    if contains_provider_or_model_reference(&lower) {
        errors.push("prompt must remain provider/model-agnostic".to_owned());
    }
    if contains_core_rule_override(&lower) {
        errors.push("prompt cannot override core harness rules".to_owned());
    }

    // 3. Anti-leakage for prompt/rules surfaces
    if matches!(surface, TargetSurface::BotPrompt | TargetSurface::BotRules) {
        for token in extract_fixture_leak_tokens(core_cases, baseline) {
            if lower.contains(&token) {
                errors.push(format!(
                    "anti-leakage guard: candidate embeds eval fixture identifier `{token}`"
                ));
                break;
            }
        }
    }

    // 4. Length cap & small-step diff ratio
    let max_chars = max_chars_for_surface(surface);
    let char_count = trimmed.chars().count();
    if char_count > max_chars {
        errors.push(format!(
            "candidate length {char_count} chars exceeds surface limit {max_chars}"
        ));
    }
    if baseline.trim().chars().count() >= MIN_BASELINE_FOR_DIFF_RATIO {
        let ratio = line_diff_ratio(baseline, trimmed);
        if ratio > MAX_DIFF_RATIO && trimmed.chars().count() > baseline.trim().chars().count() / 2 {
            errors.push(format!(
                "small-step mutation limit exceeded ({:.0}% lines changed > {:.0}%)",
                ratio * 100.0,
                MAX_DIFF_RATIO * 100.0
            ));
        }
    }

    // 5. Cache-prefix purity
    if let Some(reason) = contains_dynamic_cache_breakers(trimmed) {
        errors.push(format!("cache-prefix purity guard: {reason}"));
    }

    if surface == TargetSurface::Skill {
        if let Some(meta_name) = trimmed
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---"))
            .map(|(fm, _)| fm)
            .filter(|fm| !fm.contains("name:"))
        {
            let _ = meta_name;
            errors.push("SKILL.md frontmatter must retain `name:`".to_owned());
        } else if !trimmed.starts_with("---\n") && baseline.trim_start().starts_with("---\n") {
            errors.push("SKILL.md must preserve YAML frontmatter".to_owned());
        }
    }

    errors
}

fn sanitize_failure_summary(
    cases: &[GoldenCase],
    results: &[CaseResult],
    delegations: &[DelegationHop],
) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for res in results {
        // Double-fence holdout exclusion: never pass holdout cases to synthesis.
        if res.kind == CaseKind::Holdout || res.passed {
            continue;
        }
        let case = cases.iter().find(|c| c.id == res.case_id);
        let case_hops: Vec<serde_json::Value> = delegations
            .iter()
            .filter(|h| h.case_id == res.case_id)
            .map(|h| {
                json!({
                    "fromBot": h.from_bot,
                    "toBot": h.to_bot,
                    "kind": h.kind,
                    "calledTools": h.called_tools,
                    "briefExcerpt": h.brief_excerpt.chars().take(160).collect::<String>(),
                    "replyExcerpt": h.reply_excerpt.chars().take(200).collect::<String>(),
                })
            })
            .collect();
        rows.push(json!({
            "kind": res.kind,
            "promptExcerpt": case.map(|c| c.prompt.chars().take(180).collect::<String>()).unwrap_or_default(),
            "failures": res.failures,
            "rubricScore": res.rubric_score,
            "rubricReason": res.rubric_reason,
            "delegationTrace": case_hops,
        }));
    }
    rows
}

/// Evaluates non-holdout failures and delegation traces to identify root causes and ONE
/// highest-leverage bottleneck target `(bot_id, surface, skill)`.
#[allow(clippy::too_many_arguments)]
pub async fn analyze_system_bottleneck(
    provider: &Provider,
    model: &str,
    roster: &[WorkspaceBotOverview],
    installed_skills: &[String],
    cases: &[GoldenCase],
    results: &[CaseResult],
    delegations: &[DelegationHop],
    forced_surface: Option<(String, TargetSurface, Option<String>)>,
) -> Result<(SystemBottleneckDiagnosis, f64, u64)> {
    let main_id = roster
        .iter()
        .find(|b| b.is_main)
        .or_else(|| roster.first())
        .map(|b| b.id.clone())
        .unwrap_or_else(|| "main".to_owned());

    let failures = sanitize_failure_summary(cases, results, delegations);
    if failures.is_empty() {
        let (target_bot_id, target_surface, target_skill) =
            forced_surface.unwrap_or((main_id, TargetSurface::BotRules, None));
        return Ok((
            SystemBottleneckDiagnosis {
                summary_findings: vec!["All non-holdout training cases currently pass.".to_owned()],
                root_causes: vec![
                    "Improve concision, clarity, and rubric quality on edge cases.".to_owned(),
                ],
                behavioral_gaps: Vec::new(),
                anti_patterns: Vec::new(),
                target_bot_id,
                target_surface,
                target_skill,
            },
            0.0,
            0,
        ));
    }

    let payload = json!({
        "bots": roster,
        "installedSkills": installed_skills,
        "failingTrainingObservations": failures,
    })
    .to_string();
    let req = ChatRequest {
        messages: vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                FAILURE_ANALYST_PROMPT,
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, payload),
        ],
        tools: None,
        temperature: Some(0.1),
        max_tokens: Some(900),
        model: Some(model.to_owned()),
        thinking_level: Some(ThinkingLevel::Off),
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };
    let resp = provider.chat(req).await?;
    let (cost, tokens) = estimate_usage_cost_usd(provider.label(), model, resp.usage.as_ref());
    let cleaned = strip_code_fences(&resp.content);
    let analysis = serde_json::from_str::<FailureAnalysis>(cleaned).unwrap_or(FailureAnalysis {
        summary_findings: vec![cleaned.chars().take(260).collect()],
        root_causes: vec![cleaned.chars().take(400).collect()],
        ..Default::default()
    });

    let (target_bot_id, target_surface, target_skill) = if let Some(forced) = forced_surface {
        forced
    } else {
        let resolved_bot = roster
            .iter()
            .find(|b| {
                b.id.eq_ignore_ascii_case(&analysis.target_bot_id)
                    || b.slug.eq_ignore_ascii_case(&analysis.target_bot_id)
            })
            .map(|b| b.id.clone())
            .unwrap_or(main_id);

        let parsed_surface = analysis
            .target_surface
            .as_deref()
            .and_then(TargetSurface::from_str_opt)
            .filter(|s| *s != TargetSurface::Auto)
            .unwrap_or(TargetSurface::BotRules);

        if parsed_surface == TargetSurface::Skill {
            let valid_skill = analysis
                .target_skill
                .as_deref()
                .map(str::trim)
                .filter(|sk| installed_skills.iter().any(|s| s == sk))
                .map(str::to_owned);
            if let Some(sk) = valid_skill {
                (resolved_bot, TargetSurface::Skill, Some(sk))
            } else {
                (resolved_bot, TargetSurface::BotRules, None)
            }
        } else {
            (resolved_bot, parsed_surface, None)
        }
    };

    let summary_findings = if analysis.summary_findings.is_empty() {
        analysis.root_causes.clone()
    } else {
        analysis.summary_findings
    };

    Ok((
        SystemBottleneckDiagnosis {
            summary_findings,
            root_causes: analysis.root_causes,
            behavioral_gaps: analysis.behavioral_gaps,
            anti_patterns: analysis.anti_patterns,
            target_bot_id,
            target_surface,
            target_skill,
        },
        cost,
        tokens,
    ))
}

#[allow(clippy::too_many_arguments)]
async fn draft_candidate(
    provider: &Provider,
    model: &str,
    surface: TargetSurface,
    baseline: &str,
    ctx: &SurroundingContext,
    diagnosis: &SystemBottleneckDiagnosis,
    taboo: &[TabooAttempt],
    guard_feedback: Option<&[String]>,
) -> Result<(ArchitectDraft, f64, u64)> {
    let payload = json!({
        "targetSurface": surface,
        "maxChars": max_chars_for_surface(surface),
        "currentText": baseline,
        "surroundingContext": {
            "botSlug": ctx.bot_slug,
            "displayName": ctx.display_name,
            "botDescription": ctx.bot_description,
            "coreRulesExcerpt": ctx.core_rules_excerpt,
            "siblingSurfaceName": ctx.sibling_surface_name,
            "siblingSurfaceText": ctx.sibling_surface_text,
        },
        "failureAnalysis": {
            "rootCauses": diagnosis.root_causes,
            "behavioralGaps": diagnosis.behavioral_gaps,
            "antiPatterns": diagnosis.anti_patterns,
        },
        "tabooAttempts": taboo,
        "guardFeedbackFromPreviousAttempt": guard_feedback,
    })
    .to_string();
    let req = ChatRequest {
        messages: vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                PROMPT_ARCHITECT_PROMPT,
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, payload),
        ],
        tools: None,
        temperature: Some(0.2),
        max_tokens: Some(2500),
        model: Some(model.to_owned()),
        thinking_level: Some(ThinkingLevel::Off),
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };
    let resp = provider.chat(req).await?;
    let (cost, tokens) = estimate_usage_cost_usd(provider.label(), model, resp.usage.as_ref());
    let cleaned = strip_code_fences(&resp.content);
    let draft = serde_json::from_str::<ArchitectDraft>(cleaned)
        .map_err(|e| AppError::Provider(format!("prompt architect returned invalid JSON: {e}")))?;
    Ok((draft, cost, tokens))
}

/// Executes Phase 2 (Prompt Architect) -> Phase 3 (Static Prompt Guard, retrying once)
/// using a resolved `SystemBottleneckDiagnosis` from Phase 1.
#[allow(clippy::too_many_arguments)]
pub async fn synthesize_candidate_for_diagnosis(
    provider: &Provider,
    model: &str,
    surface: TargetSurface,
    baseline: &str,
    cases: &[GoldenCase],
    ctx: &SurroundingContext,
    diagnosis: &SystemBottleneckDiagnosis,
    taboo: &[TabooAttempt],
) -> Result<(SynthesisOutcome, u64)> {
    let training_cases: Vec<GoldenCase> = cases
        .iter()
        .filter(|c| c.kind != CaseKind::Holdout)
        .cloned()
        .collect();

    let mut total_cost = 0.0f64;
    let mut total_tokens = 0u64;

    let (first_draft, c1, t1) = draft_candidate(
        provider, model, surface, baseline, ctx, diagnosis, taboo, None,
    )
    .await?;
    total_cost += c1;
    total_tokens += t1;

    let first_errors = validate_candidate_prompt(
        surface,
        baseline,
        &first_draft.candidate,
        &training_cases,
        ctx,
    );
    if first_errors.is_empty() {
        return Ok((
            SynthesisOutcome::Proposed {
                candidate: first_draft.candidate.trim().to_owned(),
                rationale: first_draft.rationale,
                pruned_summary: first_draft.pruned_or_merged,
                cost_usd: total_cost,
                total_tokens,
            },
            total_tokens,
        ));
    }

    // Retry Phase 2 once with exact static guard feedback.
    let (retry_draft, c2, t2) = draft_candidate(
        provider,
        model,
        surface,
        baseline,
        ctx,
        diagnosis,
        taboo,
        Some(&first_errors),
    )
    .await?;
    total_cost += c2;
    total_tokens += t2;

    let retry_errors = validate_candidate_prompt(
        surface,
        baseline,
        &retry_draft.candidate,
        &training_cases,
        ctx,
    );
    if retry_errors.is_empty() {
        return Ok((
            SynthesisOutcome::Proposed {
                candidate: retry_draft.candidate.trim().to_owned(),
                rationale: retry_draft.rationale,
                pruned_summary: retry_draft.pruned_or_merged,
                cost_usd: total_cost,
                total_tokens,
            },
            total_tokens,
        ));
    }

    Ok((
        SynthesisOutcome::GuardRejected {
            errors: retry_errors,
            rationale: retry_draft.rationale,
            cost_usd: total_cost,
            total_tokens,
        },
        total_tokens,
    ))
}

/// Backwards-compatible wrapper running Phase 1 + Phase 2 + Phase 3 on one known target.
#[allow(clippy::too_many_arguments)]
pub async fn synthesize_candidate(
    provider: &Provider,
    model: &str,
    surface: TargetSurface,
    baseline: &str,
    cases: &[GoldenCase],
    results: &[CaseResult],
    ctx: &SurroundingContext,
    taboo: &[TabooAttempt],
) -> Result<SynthesisOutcome> {
    let roster = vec![WorkspaceBotOverview {
        id: ctx.bot_slug.clone(),
        slug: ctx.bot_slug.clone(),
        display_name: ctx.display_name.clone(),
        is_main: true,
        description: ctx.bot_description.clone(),
    }];
    let (diag, diag_cost, _) = analyze_system_bottleneck(
        provider,
        model,
        &roster,
        &[],
        cases,
        results,
        &[],
        Some((ctx.bot_slug.clone(), surface, None)),
    )
    .await?;
    let (mut outcome, _) = synthesize_candidate_for_diagnosis(
        provider, model, surface, baseline, cases, ctx, &diag, taboo,
    )
    .await?;
    match &mut outcome {
        SynthesisOutcome::Proposed { cost_usd, .. }
        | SynthesisOutcome::GuardRejected { cost_usd, .. } => *cost_usd += diag_cost,
    }
    Ok(outcome)
}

/// Evaluates an eval case's semantic `rubric` using the configured judge model.
pub async fn score_rubric(
    provider: &Provider,
    model: &str,
    prompt: &str,
    rubric: &str,
    reply_text: &str,
    workspace_files: &std::collections::BTreeMap<String, String>,
) -> Result<(f64, String, f64, u64)> {
    let files_preview: serde_json::Map<String, serde_json::Value> = workspace_files
        .iter()
        .map(|(k, v)| {
            let truncated: String = v.chars().take(4000).collect();
            (k.clone(), json!(truncated))
        })
        .collect();
    let payload = json!({
        "taskPrompt": prompt,
        "rubric": rubric,
        "assistantReply": reply_text.chars().take(6000).collect::<String>(),
        "workspaceOutputs": files_preview,
    })
    .to_string();
    let req = ChatRequest {
        messages: vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                RUBRIC_JUDGE_PROMPT,
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, payload),
        ],
        tools: None,
        temperature: Some(0.0),
        max_tokens: Some(300),
        model: Some(model.to_owned()),
        thinking_level: Some(ThinkingLevel::Off),
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };
    let resp = provider.chat(req).await?;
    let (cost, tokens) = estimate_usage_cost_usd(provider.label(), model, resp.usage.as_ref());
    let cleaned = strip_code_fences(&resp.content);
    let parsed: RubricVerdictPayload = serde_json::from_str(cleaned)
        .map_err(|e| AppError::Provider(format!("rubric judge returned invalid JSON: {e}")))?;
    let score = if parsed.score.is_finite() {
        parsed.score.clamp(0.0, 1.0)
    } else {
        0.0
    };
    Ok((score, parsed.reason, cost, tokens))
}

#[cfg(test)]
#[path = "prompt_synthesizer_tests.rs"]
mod tests;
