//! Domain helpers for dispatching Build Space session prompts directly to assigned project bots.

use std::collections::HashSet;

use rushdino_common::{
    models::{Message, Role},
    Result,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    agent_manager::{AgentTemplate, MAIN_BOT_ID},
    agent_message_store::{AgentMessageState, SendMessageOptions},
    bot_tasks::{BotTaskStore, CreateBotTaskInput},
    caller::PermissionPolicy,
    team_ops::normalize_agent_name,
};

#[derive(Debug, Clone)]
pub struct BuildBotDispatchTarget {
    pub agent_id: String,
    pub role_label: String,
    pub responsibilities: String,
    pub file_scope: String,
}

#[derive(Debug, Clone)]
pub struct BuildBotDispatchRequest {
    pub session_id: String,
    pub session_title: String,
    pub conversation_id: String,
    pub mission_id: String,
    pub project_id: Option<String>,
    pub project_name: String,
    pub repo_path: String,
    pub branch_label: String,
    pub execution_mode: String,
    pub project_instructions: String,
    pub operator_message: String,
    pub targets: Vec<BuildBotDispatchTarget>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildBotDispatchItem {
    pub agent_id: String,
    pub role_label: String,
    pub message_id: String,
    pub task_id: String,
}

impl crate::engine::AgentEngine {
    /// Fans out an operator Build Session message directly to the inbox of every eligible assigned
    /// project bot, creating linked `build:<session_id>` board tasks and waking `InboxDispatcher`.
    /// Returns an empty vector (without writing to the conversation) when no eligible bots match,
    /// allowing the caller to fall back cleanly to `main_coordinator`.
    pub async fn dispatch_build_to_assigned_bots(
        &self,
        mut req: BuildBotDispatchRequest,
    ) -> Result<Vec<BuildBotDispatchItem>> {
        let raw_targets = std::mem::take(&mut req.targets);
        let mut seen = HashSet::new();
        let mut resolved: Vec<(BuildBotDispatchTarget, AgentTemplate)> = Vec::new();
        for mut target in raw_targets {
            let normalized = normalize_agent_name(&target.agent_id);
            if normalized.is_empty() || normalized == MAIN_BOT_ID || !seen.insert(normalized.clone())
            {
                continue;
            }
            let Some(template) = self.agent_manager.get(&normalized) else {
                continue;
            };
            if !template.inbox_enabled {
                continue;
            }
            target.agent_id = template.name.clone();
            if target.role_label.trim().is_empty() {
                target.role_label = template
                    .display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&template.name)
                    .to_owned();
            }
            resolved.push((target, template));
        }

        if resolved.is_empty() {
            return Ok(Vec::new());
        }

        let user_msg = Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            req.operator_message.trim(),
        );
        self.conversation
            .save_message(&req.conversation_id, &user_msg)
            .await?;

        let task_store = BotTaskStore::new(self.pool.clone());
        let mut labels = vec![format!("build:{}", req.session_id)];
        if let Some(pid) = req
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            labels.push(format!("project:{pid}"));
        }

        let mut dispatched = Vec::with_capacity(resolved.len());
        for (target, template) in resolved {
            let choice = self.background.choose(&template).await;
            let brief = format_assigned_bot_brief(&req, &target);
            let boundaries = (!target.file_scope.trim().is_empty())
                .then(|| target.file_scope.trim().to_owned());

            let message = self
                .message_store
                .send_structured(SendMessageOptions {
                    from: MAIN_BOT_ID.to_owned(),
                    to: target.agent_id.clone(),
                    content: brief,
                    state: AgentMessageState::Pending,
                    kind: Some("request".to_owned()),
                    mission_id: Some(req.mission_id.clone()),
                    root_chat_conversation_id: Some(req.conversation_id.clone()),
                    boundaries: boundaries.clone(),
                    expected_proof: template.proof_requirements.clone(),
                    assignment_profile_id: choice.profile_id,
                    assignment_model: Some(choice.model),
                    permission_policy: Some(PermissionPolicy::Standard),
                    permission_task: Some(req.operator_message.clone()),
                    permission_verified: Some(true),
                    ..Default::default()
                })
                .await?;

            let task_title = build_task_title(&target.role_label, &req.session_title, &req.operator_message);
            let mut desc_parts = Vec::new();
            if !target.responsibilities.trim().is_empty() {
                desc_parts.push(format!("Responsibilities: {}", target.responsibilities.trim()));
            }
            if let Some(scope) = &boundaries {
                desc_parts.push(format!("File scope: {scope}"));
            }
            desc_parts.push(format!("Request: {}", req.operator_message.trim()));

            let created_task = task_store
                .create(CreateBotTaskInput {
                    title: task_title,
                    description: desc_parts.join("\n"),
                    status: Some("in_progress".to_owned()),
                    priority: Some("medium".to_owned()),
                    assigned_agent: Some(target.agent_id.clone()),
                    expected_proof: template.proof_requirements.clone(),
                    labels: labels.clone(),
                    created_by: Some("build-space".to_owned()),
                })
                .await?;
            let linked_task = task_store
                .mark_dispatched(&created_task.id, &target.agent_id, &message.id)
                .await?;

            dispatched.push(BuildBotDispatchItem {
                agent_id: target.agent_id,
                role_label: target.role_label,
                message_id: message.id,
                task_id: linked_task.id,
            });
        }

        self.notify_inbox();
        Ok(dispatched)
    }
}

fn format_assigned_bot_brief(req: &BuildBotDispatchRequest, target: &BuildBotDispatchTarget) -> String {
    let repo = if req.repo_path.trim().is_empty() {
        "(workspace default)"
    } else {
        req.repo_path.trim()
    };
    let mut lines = vec![format!(
        "[Build Session: {id} | Project: {project} | Repo: {repo} | Branch: {branch} | Mode: {mode} | Dispatch: assigned_bots | Mission: {mission} | Board label: build:{id}]",
        id = req.session_id,
        project = req.project_name,
        branch = req.branch_label,
        mode = req.execution_mode,
        mission = req.mission_id,
    )];
    lines.push(format!("Assigned Role: {}", target.role_label));
    if !target.responsibilities.trim().is_empty() {
        lines.push(format!("Your Responsibilities: {}", target.responsibilities.trim()));
    }
    if !target.file_scope.trim().is_empty() {
        lines.push(format!("File Scope: {}", target.file_scope.trim()));
    }
    if !req.project_instructions.trim().is_empty() {
        lines.push(format!("Project Instructions:\n{}", req.project_instructions.trim()));
    }
    lines.push(format!("Operator Request:\n{}", req.operator_message.trim()));
    lines.push(
        "Stay within your assigned responsibilities and file scope (use read-only inspection elsewhere), verify your work with real commands/tests, and reply concisely to `main` with modified paths and observed proof."
            .to_owned(),
    );
    lines.join("\n\n")
}

fn build_task_title(role_label: &str, session_title: &str, operator_message: &str) -> String {
    let summary_source = if operator_message.trim().is_empty() {
        session_title.trim()
    } else {
        operator_message.trim()
    };
    let single_line: String = summary_source
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let prefix = format!("[{}] ", role_label.trim());
    let max_body = 140usize.saturating_sub(prefix.chars().count());
    let body: String = single_line.chars().take(max_body).collect();
    format!("{prefix}{body}")
}
