use chrono::Utc;
use uuid::Uuid;

use rushdino_common::Result;

use super::{
    inbox_queue_key, is_inbox_conversation, origin_of_conversation, policy_key, AgentMessage,
    AgentMessageState, AgentMessageStore, SendMessageOptions,
};

impl AgentMessageStore {
    pub async fn send(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        reply_to_message_id: Option<&str>,
    ) -> Result<AgentMessage> {
        self.send_structured(SendMessageOptions {
            from: from.to_owned(),
            to: to.to_owned(),
            content: content.to_owned(),
            state,
            reply_to_message_id: reply_to_message_id.map(str::to_owned),
            ..Default::default()
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn send_assignment(
        &self,
        from: &str,
        to: &str,
        content: &str,
        state: AgentMessageState,
        assignment: (&str, &str, &str),
    ) -> Result<AgentMessage> {
        self.send_structured(SendMessageOptions {
            from: from.to_owned(),
            to: to.to_owned(),
            content: content.to_owned(),
            state,
            assignment_tier: Some(assignment.0.to_owned()),
            assignment_profile_id: Some(assignment.1.to_owned()),
            assignment_model: Some(assignment.2.to_owned()),
            ..Default::default()
        })
        .await
    }

    pub async fn send_structured(&self, opts: SendMessageOptions) -> Result<AgentMessage> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let context = crate::runtime_context::current_tool_execution_context();

        let permission_policy = opts.permission_policy.unwrap_or_else(|| {
            context
                .as_ref()
                .map(|ctx| ctx.permission_policy)
                .unwrap_or_default()
        });
        let permission_verified = opts
            .permission_verified
            .unwrap_or_else(|| context.as_ref().is_some_and(|ctx| ctx.permission_verified));
        let permission_task = opts
            .permission_task
            .or_else(|| context.as_ref().and_then(|ctx| ctx.permission_task.clone()));

        let root_chat_conversation_id = opts.root_chat_conversation_id.or_else(|| {
            context.as_ref().and_then(|ctx| {
                ctx.root_chat
                    .as_ref()
                    .map(|root| root.conversation_id.clone())
                    .or_else(|| {
                        ctx.conversation_id
                            .as_deref()
                            .filter(|conv| !is_inbox_conversation(conv))
                            .map(str::to_owned)
                    })
                    .or_else(|| {
                        origin_of_conversation(ctx.conversation_id.as_deref()).map(str::to_owned)
                    })
            })
        });
        let root_run_id = opts.root_run_id.or_else(|| {
            context
                .as_ref()
                .and_then(|ctx| ctx.root_run_id.clone().or_else(|| ctx.run_id.clone()))
        });
        let mission_id = opts.mission_id.or_else(|| {
            context
                .as_ref()
                .and_then(|ctx| ctx.mission_id.clone().or_else(|| ctx.run_id.clone()))
        });
        let hop_count = opts.hop_count.unwrap_or_else(|| {
            context
                .as_ref()
                .map(|ctx| {
                    if ctx
                        .conversation_id
                        .as_deref()
                        .is_some_and(is_inbox_conversation)
                    {
                        ctx.hop_count.saturating_add(1)
                    } else {
                        ctx.hop_count
                    }
                })
                .unwrap_or(0)
        });

        let queue_key = if opts.to == "main" {
            "main".to_owned()
        } else {
            inbox_queue_key(
                &opts.to,
                root_chat_conversation_id.as_deref().or_else(|| {
                    origin_of_conversation(
                        context
                            .as_ref()
                            .and_then(|ctx| ctx.conversation_id.as_deref()),
                    )
                }),
            )
        };

        let kind = opts
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("request")
            .to_owned();
        let artifact_refs_json = if opts.artifact_refs.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&opts.artifact_refs).map_err(|e| {
                rushdino_common::AppError::Agent(format!("invalid artifact_refs: {e}"))
            })?)
        };

        let assignment_tier = opts.assignment_tier;
        let assignment_profile_id = opts.assignment_profile_id;
        let assignment_model = opts.assignment_model;
        let loop_id = opts.loop_id;

        sqlx::query(
            "INSERT INTO agent_messages \
             (id, from_agent, to_agent, content, read, created_at, state, reply_to_message_id, \
              failure_reason, queue_key, permission_policy, permission_task, assignment_tier, \
              assignment_profile_id, assignment_model, mission_id, root_chat_conversation_id, \
              root_run_id, loop_id, kind, expected_proof, boundaries, oversight_override, artifact_refs_json, \
              hop_count, permission_verified, channel_card) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)",
        )
        .bind(&id)
        .bind(&opts.from)
        .bind(&opts.to)
        .bind(&opts.content)
        .bind(&now)
        .bind(opts.state.as_str())
        .bind(&opts.reply_to_message_id)
        .bind(&queue_key)
        .bind(policy_key(permission_policy))
        .bind(&permission_task)
        .bind(&assignment_tier)
        .bind(&assignment_profile_id)
        .bind(&assignment_model)
        .bind(&mission_id)
        .bind(&root_chat_conversation_id)
        .bind(&root_run_id)
        .bind(&loop_id)
        .bind(&kind)
        .bind(&opts.expected_proof)
        .bind(&opts.boundaries)
        .bind(&opts.oversight_override)
        .bind(&artifact_refs_json)
        .bind(i64::from(hop_count))
        .bind(i64::from(permission_verified))
        .bind(&opts.channel_card)
        .execute(self.pool.as_ref())
        .await?;

        if opts.state == AgentMessageState::Pending {
            self.message_notify.notify_one();
        }

        Ok(AgentMessage {
            id,
            from_agent: opts.from,
            to_agent: opts.to,
            content: opts.content,
            read: false,
            created_at: now,
            state: opts.state,
            reply_to_message_id: opts.reply_to_message_id,
            failure_reason: None,
            assignment_tier,
            assignment_profile_id,
            assignment_model,
            mission_id,
            root_chat_conversation_id,
            root_run_id,
            loop_id,
            kind,
            expected_proof: opts.expected_proof,
            boundaries: opts.boundaries,
            oversight_override: opts.oversight_override,
            artifact_refs: opts.artifact_refs,
            hop_count,
            channel_card: opts.channel_card,
            permission_policy,
            permission_task: if permission_verified {
                permission_task
            } else {
                None
            },
            permission_verified,
        })
    }
}
