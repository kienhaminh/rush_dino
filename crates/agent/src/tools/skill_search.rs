use std::{collections::HashSet, sync::Arc};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    caller::TurnAuthority,
    runtime_registry::{RuntimeKind, RuntimeRegistry, CLOUD_RUNTIME_ID},
    skill_manager::SkillManager,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillSearchArgs {
    /// Words describing the skill, such as `release notes` or `code review`.
    pub query: String,
    /// Most skills to return (default 5).
    #[serde(default, deserialize_with = "super::deserialize_present_u64")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: Option<u64>,
}

pub(crate) fn allows_device_skills(ctx: &ToolContext) -> bool {
    let trusted_turn =
        ctx.turn == TurnAuthority::Main || ctx.desktop_turn || ctx.internal_peer_assignment;
    trusted_turn
        && ctx.source_reads.outside().is_empty()
        && crate::channel_turn::channel_of_context(ctx).is_none()
        && ctx.telegram_card_dm_id.is_none()
        && ctx.channel_receipt_id.is_none()
        && ctx.group_task_receipt.is_none()
        && ctx.loop_id.is_none()
        && ctx.pause_operator.is_none()
        && !ctx.channel_group
        && ctx.turn != TurnAuthority::Background
        && !ctx.space_binding.is_space()
}

/// Resolves the device runtime scope for skill discovery/loading under the fail-closed
/// pinning invariant: returns `None` when pinned to `"cloud"` or a disconnected runtime,
/// `Some(None)` when unpinned (all online devices), or `Some(Some(runtime_id))` when
/// pinned to a connected device.
pub(crate) fn scoped_device_runtime(
    ctx: &ToolContext,
    runtimes: &RuntimeRegistry,
) -> Option<Option<String>> {
    let Some(pref) = ctx.active_runtime() else {
        return Some(None);
    };
    if pref.eq_ignore_ascii_case(CLOUD_RUNTIME_ID) {
        return None;
    }
    let matched = runtimes.find(&pref)?;
    if matched.kind == RuntimeKind::Device {
        Some(Some(matched.runtime_id))
    } else {
        None
    }
}

pub struct SkillSearchTool {
    skills: Arc<SkillManager>,
    runtimes: Option<Arc<RuntimeRegistry>>,
}

impl SkillSearchTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self {
            skills,
            runtimes: None,
        }
    }

    pub fn with_runtimes(mut self, runtimes: Arc<RuntimeRegistry>) -> Self {
        self.runtimes = Some(runtimes);
        self
    }
}

#[async_trait]
impl TypedTool for SkillSearchTool {
    type Args = SkillSearchArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::SKILL_SEARCH;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Skills).with_concurrency_safe(true)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let limit = match args.limit {
            None => 5,
            Some(limit) if (1..=10).contains(&limit) => limit as usize,
            Some(_) => {
                return Err(AppError::Validation(
                    "limit must be an integer from 1 to 10".to_owned(),
                ));
            }
        };
        let server_skills = self.skills.search(&args.query, limit)?;
        let mut results: Vec<Value> = server_skills
            .into_iter()
            .map(|skill| json!(skill))
            .collect();
        if results.len() < limit && allows_device_skills(ctx) {
            if let Some(runtimes) = &self.runtimes {
                if let Some(runtime_scope) = scoped_device_runtime(ctx, runtimes) {
                    let mut seen: HashSet<String> = results
                        .iter()
                        .filter_map(|v| v["name"].as_str().map(str::to_owned))
                        .collect();
                    let normalized_query = args.query.trim().to_lowercase();
                    let terms: Vec<String> = normalized_query
                        .split(|character: char| !character.is_alphanumeric() && character != '-')
                        .filter(|term| !term.is_empty())
                        .map(str::to_owned)
                        .collect();
                    let mut device_matches = Vec::new();
                    for (device_name, skill) in runtimes.device_skills(runtime_scope.as_deref()) {
                        if self.skills.is_disabled(&skill.name) || seen.contains(&skill.name) {
                            continue;
                        }
                        let score = crate::skill_manager::score_skill(
                            &normalized_query,
                            &terms,
                            &skill.name.to_lowercase(),
                            &skill.description.to_lowercase(),
                        );
                        if score > 0 {
                            seen.insert(skill.name.clone());
                            device_matches.push((score, device_name, skill));
                        }
                    }
                    device_matches.sort_by(|(a_score, _, a), (b_score, _, b)| {
                        b_score.cmp(a_score).then_with(|| a.name.cmp(&b.name))
                    });
                    for (_, device_name, skill) in
                        device_matches.into_iter().take(limit - results.len())
                    {
                        results.push(json!({
                            "name": skill.name,
                            "description": skill.description,
                            "source": format!("device:{device_name}"),
                        }));
                    }
                }
            }
        }
        Ok(json!({"skills": results}).to_string())
    }
}

#[cfg(test)]
#[path = "skill_search_tests.rs"]
mod tests;
