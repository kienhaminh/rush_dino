//! Isolated evaluation turn runner that executes a cloned bot organization inside a fenced
//! temporary workspace with strictly allowlisted non-side-effect tools, synchronous in-memory
//! peer delegation (`EvalDelegateTool`), and multi-layer budget/token enforcement.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

use async_trait::async_trait;
use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{types::Usage, Provider};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    agent_manager::AgentTemplate,
    engine::AgentConfig,
    react_loop::run_react_loop,
    runtime_context::ToolExecutionContext,
    skill_manager::SkillManager,
    system_prompt::runtime_prompt,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::{
        message_agent::MessageAgentArgs, skill_load::SkillLoadTool, skill_search::SkillSearchTool,
    },
};

const EVAL_SAFE_TOOLS: &[&str] = &["read", "write", "edit", "glob", "grep", "bash"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalCostRole {
    Bot,
    Judge,
    Optimizer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalCostSnapshot {
    pub bot_cost_usd: f64,
    pub judge_cost_usd: f64,
    pub optimizer_cost_usd: f64,
    pub total_cost_usd: f64,
    pub total_tokens: u64,
    pub exhausted_reason: Option<String>,
}

/// Thread-safe spend and token guardrail shared across Main turns, delegated peers,
/// rubric judge calls, and prompt optimization phases.
#[derive(Debug)]
pub struct EvalBudgetTracker {
    bot_micro_usd: AtomicI64,
    judge_micro_usd: AtomicI64,
    optimizer_micro_usd: AtomicI64,
    total_tokens: AtomicU64,
    max_budget_micro_usd: i64,
    max_total_tokens: u64,
}

impl EvalBudgetTracker {
    pub fn new(max_budget_usd: f64, max_total_tokens: u64) -> Self {
        let clamped_usd = if max_budget_usd.is_finite() && max_budget_usd > 0.0 {
            max_budget_usd
        } else {
            1.0
        };
        let max_budget_micro_usd = (clamped_usd * 1_000_000.0).round() as i64;
        Self {
            bot_micro_usd: AtomicI64::new(0),
            judge_micro_usd: AtomicI64::new(0),
            optimizer_micro_usd: AtomicI64::new(0),
            total_tokens: AtomicU64::new(0),
            max_budget_micro_usd: max_budget_micro_usd.max(1),
            max_total_tokens: max_total_tokens.max(1_000),
        }
    }

    pub fn total_micro_usd(&self) -> i64 {
        self.bot_micro_usd.load(Ordering::Relaxed)
            + self.judge_micro_usd.load(Ordering::Relaxed)
            + self.optimizer_micro_usd.load(Ordering::Relaxed)
    }

    pub fn total_tokens(&self) -> u64 {
        self.total_tokens.load(Ordering::Relaxed)
    }

    pub fn exhausted_reason(&self) -> Option<String> {
        let spent = self.total_micro_usd();
        if spent >= self.max_budget_micro_usd {
            return Some(format!(
                "Budget cap reached (${:.3} / ${:.2})",
                spent as f64 / 1_000_000.0,
                self.max_budget_micro_usd as f64 / 1_000_000.0
            ));
        }
        let tokens = self.total_tokens();
        if tokens >= self.max_total_tokens {
            return Some(format!(
                "Token cap reached ({tokens} / {} tokens)",
                self.max_total_tokens
            ));
        }
        None
    }

    pub fn check_budget(&self) -> Result<()> {
        if let Some(reason) = self.exhausted_reason() {
            return Err(AppError::Validation(reason));
        }
        Ok(())
    }

    pub fn record_usage(
        &self,
        role: EvalCostRole,
        provider: &str,
        model: &str,
        usage: Option<&Usage>,
    ) -> (f64, u64) {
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
        self.record_raw(role, micro, tokens);
        (micro as f64 / 1_000_000.0, tokens)
    }

    pub fn record_raw(&self, role: EvalCostRole, cost_micro_usd: i64, tokens: u64) {
        let slot = match role {
            EvalCostRole::Bot => &self.bot_micro_usd,
            EvalCostRole::Judge => &self.judge_micro_usd,
            EvalCostRole::Optimizer => &self.optimizer_micro_usd,
        };
        slot.fetch_add(cost_micro_usd.max(0), Ordering::Relaxed);
        self.total_tokens.fetch_add(tokens, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> EvalCostSnapshot {
        let bot = self.bot_micro_usd.load(Ordering::Relaxed);
        let judge = self.judge_micro_usd.load(Ordering::Relaxed);
        let optimizer = self.optimizer_micro_usd.load(Ordering::Relaxed);
        let total = bot + judge + optimizer;
        EvalCostSnapshot {
            bot_cost_usd: bot as f64 / 1_000_000.0,
            judge_cost_usd: judge as f64 / 1_000_000.0,
            optimizer_cost_usd: optimizer as f64 / 1_000_000.0,
            total_cost_usd: total as f64 / 1_000_000.0,
            total_tokens: self.total_tokens(),
            exhausted_reason: self.exhausted_reason(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EvalDelegationHop {
    pub from_bot: String,
    pub to_bot: String,
    pub kind: String,
    pub brief_excerpt: String,
    pub reply_excerpt: String,
    pub called_tools: Vec<String>,
    pub total_tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone)]
pub struct IsolatedEvalTurnRequest {
    pub bot: AgentTemplate,
    pub team_bots: Vec<AgentTemplate>,
    pub workspace_dir: PathBuf,
    pub skills_dir_override: Option<PathBuf>,
    pub prompt: String,
    pub max_tool_rounds: usize,
    pub max_delegations: usize,
    pub max_hops: u8,
    pub model_override: Option<String>,
    pub cancellation_token: Option<CancellationToken>,
    pub budget: Option<Arc<EvalBudgetTracker>>,
}

#[derive(Debug, Clone)]
pub struct IsolatedEvalTurnOutput {
    pub ended_cleanly: bool,
    pub reply_text: String,
    pub called_tools: Vec<String>,
    pub loaded_skills: Vec<String>,
    pub delegations: Vec<EvalDelegationHop>,
    pub usage: Option<Usage>,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub wall_ms: u64,
}

fn estimate_cost_and_tokens(provider: &str, model: &str, usage: Option<&Usage>) -> (f64, u64) {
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

fn assemble_isolated_system_prompt(
    bot: &AgentTemplate,
    workspace_dir: &Path,
    has_team: bool,
) -> String {
    let mut text = runtime_prompt(bot);
    let mut append = |section: &str| {
        let section = section.trim();
        if !section.is_empty() {
            text.push_str("\n\n");
            text.push_str(section);
        }
    };
    append(chat_prompt!(core.chat_style));
    append(chat_prompt!(desktop.skill_search));
    if let Some(skills) = bot
        .skills
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        append(&format!(chat_prompt!(teamwork.assigned_skills), skills));
    }
    if has_team {
        append(chat_prompt!(teamwork.coordination));
    }
    if !bot.description.trim().is_empty() {
        append(&format!(
            chat_prompt!(teamwork.role),
            bot.description.trim()
        ));
    }
    append(&format!(
        chat_prompt!(space.folder),
        workspace_dir.display()
    ));
    text
}

fn build_isolated_roster_message(caller_id: &str, team_bots: &[AgentTemplate]) -> Option<Message> {
    let items: Vec<serde_json::Value> = team_bots
        .iter()
        .filter(|b| b.id != caller_id && (b.is_main || b.inbox_enabled))
        .take(16)
        .map(|b| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), json!(b.id));
            obj.insert("slug".into(), json!(b.slug));
            obj.insert("status".into(), json!("ready"));
            let role = b.description.trim();
            if !role.is_empty() {
                obj.insert(
                    "role".into(),
                    json!(role.chars().take(100).collect::<String>()),
                );
            }
            if let Some(tags) = b
                .claim_tags
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                obj.insert("tags".into(), json!(tags));
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    let mut msg = Message::new(
        format!("eval-roster:{caller_id}"),
        Role::User,
        format!(
            chat_prompt!(teamwork.roster),
            serde_json::Value::Array(items)
        ),
    );
    msg.is_ephemeral = Some(true);
    Some(msg)
}

fn build_isolated_session_tools(
    base: &SessionToolContext,
    skills: Arc<SkillManager>,
    extra_delegate: Option<Arc<dyn Tool>>,
) -> Arc<SessionToolContext> {
    let search_tool: Arc<dyn Tool> = Arc::new(SkillSearchTool::new(skills.clone()));
    // Omit `.with_pool(...)` so eval skill loads never touch live exposure tables.
    let load_tool: Arc<dyn Tool> = Arc::new(SkillLoadTool::new(skills));
    let mut extra = vec![search_tool, load_tool];
    if let Some(delegate) = extra_delegate {
        extra.push(delegate);
    }
    Arc::new(base.restricted_to(EVAL_SAFE_TOOLS).with_added_tools(extra))
}

struct EvalDelegateTool {
    provider: Arc<Provider>,
    tool_registry: Arc<ToolRegistry>,
    base_session_ctx: Arc<SessionToolContext>,
    base_config: AgentConfig,
    workspace_dir: PathBuf,
    skills_root: PathBuf,
    caller_bot: AgentTemplate,
    team_bots: Vec<AgentTemplate>,
    max_tool_rounds: usize,
    max_delegations: usize,
    remaining_hops: u8,
    model_override: Option<String>,
    cancellation_token: Option<CancellationToken>,
    budget: Option<Arc<EvalBudgetTracker>>,
    delegations_used: Arc<AtomicUsize>,
    hops_log: Arc<Mutex<Vec<EvalDelegationHop>>>,
}

#[async_trait]
impl TypedTool for EvalDelegateTool {
    type Args = MessageAgentArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::MESSAGE_AGENT;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents)
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if self
            .cancellation_token
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(AppError::Validation("Eval run cancelled".into()));
        }
        if let Some(budget) = &self.budget {
            budget.check_budget()?;
        }
        if self.remaining_hops == 0 {
            return Err(AppError::Validation(
                "Eval delegation hop limit reached; complete the task with available outputs."
                    .into(),
            ));
        }
        let used = self.delegations_used.fetch_add(1, Ordering::SeqCst);
        if used >= self.max_delegations {
            return Err(AppError::Validation(format!(
                "Eval delegation budget reached ({} calls); synthesize your final response now.",
                self.max_delegations
            )));
        }

        let target_selector = args.to.trim();
        let peer = self
            .team_bots
            .iter()
            .find(|b| {
                b.id.eq_ignore_ascii_case(target_selector)
                    || b.slug.eq_ignore_ascii_case(target_selector)
                    || b.display_name
                        .as_deref()
                        .is_some_and(|d| d.eq_ignore_ascii_case(target_selector))
            })
            .cloned()
            .ok_or_else(|| {
                AppError::Validation(format!(
                    "Unknown teammate `{target_selector}` in workspace roster"
                ))
            })?;

        let kind = args
            .kind
            .as_ref()
            .map(|k| k.as_str().to_owned())
            .unwrap_or_else(|| "request".to_owned());

        let mut peer_prompt = args.content.clone();
        if let Some(proof) = args
            .expected_proof
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            peer_prompt.push_str("\n\nExpected proof of work:\n");
            peer_prompt.push_str(proof);
        }
        if let Some(bounds) = args
            .boundaries
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            peer_prompt.push_str("\n\nBoundaries:\n");
            peer_prompt.push_str(bounds);
        }

        let skills_mgr = Arc::new(SkillManager::new(self.skills_root.clone()));
        let nested_delegate: Option<Arc<dyn Tool>> = if self.remaining_hops > 1 {
            Some(Arc::new(EvalDelegateTool {
                provider: self.provider.clone(),
                tool_registry: self.tool_registry.clone(),
                base_session_ctx: self.base_session_ctx.clone(),
                base_config: self.base_config.clone(),
                workspace_dir: self.workspace_dir.clone(),
                skills_root: self.skills_root.clone(),
                caller_bot: peer.clone(),
                team_bots: self.team_bots.clone(),
                max_tool_rounds: self.max_tool_rounds,
                max_delegations: self.max_delegations,
                remaining_hops: self.remaining_hops.saturating_sub(1),
                model_override: self.model_override.clone(),
                cancellation_token: self.cancellation_token.clone(),
                budget: self.budget.clone(),
                delegations_used: self.delegations_used.clone(),
                hops_log: self.hops_log.clone(),
            }))
        } else {
            None
        };
        let peer_session_ctx =
            build_isolated_session_tools(&self.base_session_ctx, skills_mgr, nested_delegate);

        let sys_text = assemble_isolated_system_prompt(
            &peer,
            &self.workspace_dir,
            self.remaining_hops > 1 && !self.team_bots.is_empty(),
        );
        let mut sys_msg = Message::new(Uuid::new_v4().to_string(), Role::System, sys_text);
        sys_msg.cache_breakpoint = Some(true);
        let mut messages = vec![sys_msg];
        if self.remaining_hops > 1 {
            if let Some(roster_msg) = build_isolated_roster_message(&peer.id, &self.team_bots) {
                messages.push(roster_msg);
            }
        }
        messages.push(Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            peer_prompt,
        ));

        let peer_model = self
            .model_override
            .clone()
            .or_else(|| super::model_choice::model_override(&peer, &self.provider));
        let resolved_model_name = peer_model
            .clone()
            .unwrap_or_else(|| self.provider.model().to_owned());
        let peer_cfg = AgentConfig {
            max_iterations: self.max_tool_rounds.clamp(1, 20),
            acknowledge_tool_work: false,
            auto_recovery: false,
            model_override: peer_model.clone(),
            ..self.base_config.clone()
        };
        let peer_exec_ctx = ToolExecutionContext {
            actor_id: peer.id.clone(),
            actor_is_main: peer.is_main,
            workspace_override: Some(self.workspace_dir.clone()),
            space_binding: crate::mission_folders::SpaceBinding::legacy_pinned(
                "",
                self.workspace_dir.clone(),
            ),
            turn_provider: Some(self.provider.clone()),
            turn_model: peer_model,
            cancellation_token: self.cancellation_token.clone(),
            ..Default::default()
        };

        let (response, history, _timing) = Box::pin(run_react_loop(
            self.provider.clone(),
            self.tool_registry.clone(),
            peer_session_ctx,
            &peer_exec_ctx,
            messages,
            &peer_cfg,
            None,
            None,
            None,
        ))
        .await?;

        let (called_tools, _) = extract_called_and_skills(&history, &self.skills_root);
        let (cost_usd, tokens) = if let Some(budget) = &self.budget {
            budget.record_usage(
                EvalCostRole::Bot,
                self.provider.label(),
                &resolved_model_name,
                response.usage.as_ref(),
            )
        } else {
            estimate_cost_and_tokens(
                self.provider.label(),
                &resolved_model_name,
                response.usage.as_ref(),
            )
        };

        if let Ok(mut guard) = self.hops_log.lock() {
            guard.push(EvalDelegationHop {
                from_bot: self.caller_bot.slug.clone(),
                to_bot: peer.slug.clone(),
                kind: kind.clone(),
                brief_excerpt: args.content.chars().take(240).collect(),
                reply_excerpt: response.content.chars().take(300).collect(),
                called_tools: called_tools.clone(),
                total_tokens: tokens,
                cost_usd,
            });
        }

        Ok(json!({
            "delivered": true,
            "sandboxSync": true,
            "to": peer.slug,
            "kind": kind,
            "reply": response.content,
            "calledTools": called_tools,
        })
        .to_string())
    }
}

fn extract_called_and_skills(
    messages: &[Message],
    skills_root: &Path,
) -> (Vec<String>, Vec<String>) {
    let mut called_tools = Vec::new();
    let mut loaded_skills = Vec::new();
    let push_unique = |list: &mut Vec<String>, item: String| {
        if !list.iter().any(|existing| existing == &item) {
            list.push(item);
        }
    };

    for msg in messages {
        if msg.role != Role::Assistant {
            continue;
        }
        let Some(calls) = msg.tool_calls.as_ref() else {
            continue;
        };
        for call in calls {
            push_unique(&mut called_tools, call.name.clone());
            if call.name == "skill_load" {
                if let Some(name) = call.arguments.get("name").and_then(|v| v.as_str()) {
                    push_unique(&mut loaded_skills, name.to_owned());
                }
            } else if call.name == "read" {
                if let Some(raw_path) = call.arguments.get("path").and_then(|v| v.as_str()) {
                    let path = Path::new(raw_path);
                    if path.file_name().and_then(|s| s.to_str()) == Some("SKILL.md") {
                        if let Ok(rel) = path.strip_prefix(skills_root) {
                            if let Some(name) = rel.iter().next().and_then(|s| s.to_str()) {
                                push_unique(&mut loaded_skills, name.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    (called_tools, loaded_skills)
}

impl super::AgentEngine {
    pub async fn run_isolated_eval_turn(
        &self,
        req: IsolatedEvalTurnRequest,
    ) -> Result<IsolatedEvalTurnOutput> {
        if let Some(budget) = &req.budget {
            budget.check_budget()?;
        }
        let started = Instant::now();
        let skills_root = req
            .skills_dir_override
            .clone()
            .unwrap_or_else(|| self.home_dir.join("skills"));
        let skills_mgr = Arc::new(SkillManager::new(skills_root.clone()));

        let has_team = !req.team_bots.is_empty() && req.max_hops > 0 && req.max_delegations > 0;
        let hops_log = Arc::new(Mutex::new(Vec::new()));
        let delegations_used = Arc::new(AtomicUsize::new(0));
        let delegate_tool: Option<Arc<dyn Tool>> = if has_team {
            Some(Arc::new(EvalDelegateTool {
                provider: self.provider.clone(),
                tool_registry: self.tool_registry.clone(),
                base_session_ctx: self.session_ctx.clone(),
                base_config: self.config.clone(),
                workspace_dir: req.workspace_dir.clone(),
                skills_root: skills_root.clone(),
                caller_bot: req.bot.clone(),
                team_bots: req.team_bots.clone(),
                max_tool_rounds: req.max_tool_rounds,
                max_delegations: req.max_delegations,
                remaining_hops: req.max_hops,
                model_override: req.model_override.clone(),
                cancellation_token: req.cancellation_token.clone(),
                budget: req.budget.clone(),
                delegations_used,
                hops_log: hops_log.clone(),
            }))
        } else {
            None
        };

        let session_ctx =
            build_isolated_session_tools(&self.session_ctx, skills_mgr, delegate_tool);

        let sys_text = assemble_isolated_system_prompt(&req.bot, &req.workspace_dir, has_team);
        let mut sys_msg = Message::new(Uuid::new_v4().to_string(), Role::System, sys_text);
        sys_msg.cache_breakpoint = Some(true);
        let mut messages = vec![sys_msg];
        if has_team {
            if let Some(roster_msg) = build_isolated_roster_message(&req.bot.id, &req.team_bots) {
                messages.push(roster_msg);
            }
        }
        messages.push(Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            req.prompt,
        ));

        let model_override = req
            .model_override
            .clone()
            .or_else(|| super::model_choice::model_override(&req.bot, &self.provider));
        let resolved_model_name = model_override
            .clone()
            .unwrap_or_else(|| self.provider.model().to_owned());
        let eval_cfg = AgentConfig {
            max_iterations: req.max_tool_rounds.clamp(1, 24),
            acknowledge_tool_work: false,
            auto_recovery: false,
            model_override: model_override.clone(),
            ..self.config.clone()
        };

        let exec_ctx = ToolExecutionContext {
            actor_id: req.bot.id.clone(),
            actor_is_main: req.bot.is_main,
            workspace_override: Some(req.workspace_dir.clone()),
            space_binding: crate::mission_folders::SpaceBinding::legacy_pinned(
                "",
                req.workspace_dir.clone(),
            ),
            turn_provider: Some(self.provider.clone()),
            turn_model: model_override,
            cancellation_token: req.cancellation_token,
            ..Default::default()
        };

        let (response, history, _timing) = run_react_loop(
            self.provider.clone(),
            self.tool_registry.clone(),
            session_ctx,
            &exec_ctx,
            messages,
            &eval_cfg,
            None,
            None,
            None,
        )
        .await?;

        let wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (called_tools, loaded_skills) = extract_called_and_skills(&history, &skills_root);
        let ended_cleanly = response.tool_calls.is_empty()
            && !matches!(
                response.finish_reason.as_str(),
                "error" | "content_filter" | "refusal"
            );
        let (main_cost, main_tokens) = if let Some(budget) = &req.budget {
            budget.record_usage(
                EvalCostRole::Bot,
                self.provider.label(),
                &resolved_model_name,
                response.usage.as_ref(),
            )
        } else {
            estimate_cost_and_tokens(
                self.provider.label(),
                &resolved_model_name,
                response.usage.as_ref(),
            )
        };
        let delegations = hops_log
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let peer_cost: f64 = delegations.iter().map(|d| d.cost_usd).sum();
        let peer_tokens: u64 = delegations.iter().map(|d| d.total_tokens).sum();

        Ok(IsolatedEvalTurnOutput {
            ended_cleanly,
            reply_text: response.content,
            called_tools,
            loaded_skills,
            delegations,
            usage: response.usage,
            total_tokens: main_tokens.saturating_add(peer_tokens),
            cost_usd: main_cost + peer_cost,
            wall_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::{json, Value};

    struct FakeTool {
        tool_name: &'static str,
    }

    #[async_trait]
    impl crate::tool_registry::Tool for FakeTool {
        fn name(&self) -> &str {
            self.tool_name
        }
        fn description(&self) -> &str {
            "fake"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        async fn execute_with_context(
            &self,
            _: &crate::tool_contract::ToolContext,
            _: Value,
        ) -> Result<String> {
            Ok(String::new())
        }
    }

    #[test]
    fn isolated_session_excludes_side_effect_tools() {
        let base = SessionToolContext::new(vec![
            Arc::new(FakeTool { tool_name: "read" }),
            Arc::new(FakeTool { tool_name: "write" }),
            Arc::new(FakeTool { tool_name: "bash" }),
            Arc::new(FakeTool {
                tool_name: "team_tasks",
            }),
            Arc::new(FakeTool {
                tool_name: "group_chat",
            }),
            Arc::new(FakeTool {
                tool_name: "manage_bots",
            }),
            Arc::new(FakeTool {
                tool_name: "send_message",
            }),
            Arc::new(FakeTool {
                tool_name: "memory",
            }),
        ]);
        let skills = Arc::new(SkillManager::new(std::env::temp_dir()));
        let isolated = build_isolated_session_tools(&base, skills, None);
        let registry = crate::tool_registry::ToolRegistry::new();
        let (_scoped, for_turn) = isolated.for_turn(&registry);
        let defs = for_turn
            .turn_tools(&ToolExecutionContext::default(), &registry)
            .definitions();
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"read"));
        assert!(names.contains(&"write"));
        assert!(names.contains(&"bash"));
        assert!(names.contains(&"skill_search"));
        assert!(names.contains(&"skill_load"));
        assert!(!names.contains(&"team_tasks"));
        assert!(!names.contains(&"group_chat"));
        assert!(!names.contains(&"manage_bots"));
        assert!(!names.contains(&"send_message"));
        assert!(!names.contains(&"memory"));
    }

    #[test]
    fn budget_tracker_enforces_usd_and_token_caps() {
        let usd_limited = EvalBudgetTracker::new(0.50, 500_000);
        assert!(usd_limited.check_budget().is_ok());
        usd_limited.record_raw(EvalCostRole::Bot, 300_000, 10_000);
        usd_limited.record_raw(EvalCostRole::Judge, 200_000, 5_000);
        let err = usd_limited.check_budget().unwrap_err().to_string();
        assert!(err.contains("Budget cap reached"), "unexpected err: {err}");

        let token_limited = EvalBudgetTracker::new(10.0, 20_000);
        token_limited.record_raw(EvalCostRole::Optimizer, 0, 25_000);
        let tok_err = token_limited.check_budget().unwrap_err().to_string();
        assert!(
            tok_err.contains("Token cap reached"),
            "unexpected err: {tok_err}"
        );
    }
}
