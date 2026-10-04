//! Per-agent trust levels for shell commands and file writes.
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{AppError, Result};
use rushdino_security::guardrail::{
    trust_state::TrustState,
    types::{ActionCategory, TrustLevel},
};
use serde_json::Value;
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    agent_progress::humanize_agent_name,
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec, InputRequestStatus, SharedSystemBroker,
        ToolPermission,
    },
    team_ops::normalize_agent_name,
    tools::bash::ToolExecutionContext,
};

pub const GATED: [ActionCategory; 2] = [ActionCategory::Bash, ActionCategory::FsWrite];

/// Where an agent's questions are asked: the chat of the run it acts for.
#[derive(Debug, Clone)]
pub struct Chat {
    pub session_id: String,
    pub conversation_id: String,
    pub run_id: Option<String>,
}

impl Chat {
    pub fn of(context: &ToolExecutionContext) -> Option<Self> {
        let (session_id, conversation_id) = match &context.root_chat {
            Some(root) => (root.session_id.clone(), root.conversation_id.clone()),
            None => (context.session_id.clone(), context.conversation_id.clone()?),
        };
        Some(Self {
            session_id: session_id.unwrap_or_else(|| conversation_id.clone()),
            conversation_id,
            run_id: context.run_id.clone().or(context.root_run_id.clone()),
        })
    }
}

#[derive(Clone, Copy)]
enum Answer {
    Once,
    Always,
    Promote,
}

/// Trust levels per agent; an agent without a row is trusted.
pub struct TrustStore {
    pool: Arc<SqlitePool>,
    write: Mutex<()>,
}

impl TrustStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            write: Mutex::new(()),
        }
    }

    /// A newly created agent starts at L0 for every gated category.
    pub async fn mark_new(&self, agent: &str) -> Result<()> {
        let agent = normalize_agent_name(agent);
        let _write = self.write.lock().await;
        self.save(&agent, &TrustState::new(&agent)).await
    }

    pub async fn level(&self, agent: &str, category: ActionCategory) -> Result<TrustLevel> {
        let agent = normalize_agent_name(agent);
        Ok(self
            .load(&agent)
            .await?
            .map_or(TrustLevel::Trusted, |state| state.level(category)))
    }

    pub async fn set_level(
        &self,
        agent: &str,
        category: ActionCategory,
        level: TrustLevel,
    ) -> Result<()> {
        let agent = normalize_agent_name(agent);
        let _write = self.write.lock().await;
        let mut state = match self.load(&agent).await? {
            Some(state) => state,
            None => trusted(&agent),
        };
        state.set_level(category, level);
        self.save(&agent, &state).await
    }

    /// Lets the action run, or asks in the chat first. Errors carry what the model is told.
    pub async fn authorize(
        &self,
        broker: &SharedSystemBroker,
        agent: &str,
        chat: Option<&Chat>,
        category: ActionCategory,
        action: &str,
    ) -> Result<()> {
        let agent = normalize_agent_name(agent);
        let Some(state) = self.load(&agent).await? else {
            return Ok(());
        };
        let level = state.level(category);
        let pattern = pattern_of(category, action);
        let known = pattern.is_some() && state.matches_pattern(category, action);
        if level == TrustLevel::Trusted || (level == TrustLevel::Supervised && known) {
            return Ok(());
        }
        let noun = noun(category);
        let Some(chat) = chat else {
            return Err(AppError::Agent(format!(
                "{agent} needs approval for this {noun} and there is no chat to ask in; \
                 raise its trust in Settings."
            )));
        };
        let always = level == TrustLevel::Supervised && pattern.is_some();
        let promote = state.should_suggest_promotion(category);
        let spec = card(
            &agent,
            category,
            level,
            action,
            pattern.as_deref(),
            always,
            promote,
        );
        let result = broker
            .request_user_input(InputRequest {
                request_id: Uuid::new_v4().to_string(),
                session_id: chat.session_id.clone(),
                conversation_id: chat.conversation_id.clone(),
                run_id: chat.run_id.clone(),
                payload: InputRequestPayload { spec },
                created_at: Utc::now().to_rfc3339(),
            })
            .await?;
        let decision = match (result.status, result.values) {
            (InputRequestStatus::Submitted, Some(values)) => {
                values["decision"].as_str().map(str::to_owned)
            }
            _ => None,
        };
        let answer = match decision.as_deref() {
            Some("allow") => Answer::Once,
            Some("always") if always => Answer::Always,
            Some("promote") if promote => Answer::Promote,
            Some("deny") | None => {
                self.record(&agent, category, None, None).await?;
                return Err(AppError::Agent(format!("The operator denied this {noun}.")));
            }
            Some(instead) => {
                self.record(&agent, category, None, None).await?;
                return Err(AppError::Agent(format!(
                    "The operator did not allow this {noun} and answered: {instead}"
                )));
            }
        };
        self.record(&agent, category, Some(answer), pattern).await
    }

    async fn record(
        &self,
        agent: &str,
        category: ActionCategory,
        answer: Option<Answer>,
        pattern: Option<String>,
    ) -> Result<()> {
        let _write = self.write.lock().await;
        let Some(mut state) = self.load(agent).await? else {
            return Ok(());
        };
        let Some(answer) = answer else {
            state.record_denial(category);
            return self.save(agent, &state).await;
        };
        state.record_approval(category);
        let level = state.level(category);
        let remember = match answer {
            Answer::Once => false,
            Answer::Always => true,
            Answer::Promote => level == TrustLevel::Untrusted,
        };
        if let Some(pattern) = pattern.filter(|_| remember) {
            if !state.approved_patterns(category).contains(&pattern) {
                state.add_pattern(category, pattern);
            }
        }
        if matches!(answer, Answer::Promote) {
            state.promote(category);
        }
        self.save(agent, &state).await
    }

    async fn load(&self, agent: &str) -> Result<Option<TrustState>> {
        let json: Option<String> =
            sqlx::query_scalar("SELECT state FROM agent_trust WHERE agent_id=?")
                .bind(agent)
                .fetch_optional(self.pool.as_ref())
                .await?;
        json.map(|json| {
            serde_json::from_str(&json).map_err(|err| {
                AppError::Agent(format!("trust state of {agent} is unreadable: {err}"))
            })
        })
        .transpose()
    }

    async fn save(&self, agent: &str, state: &TrustState) -> Result<()> {
        let json = serde_json::to_string(state)
            .map_err(|err| AppError::Agent(format!("trust state of {agent}: {err}")))?;
        sqlx::query(
            "INSERT INTO agent_trust (agent_id, state, updated_at) VALUES (?,?,?) \
             ON CONFLICT(agent_id) DO UPDATE SET state=excluded.state, updated_at=excluded.updated_at",
        )
        .bind(agent)
        .bind(json)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }
}

/// Asks about a coding agent's shell commands and file changes as its caller's trust level asks.
pub struct TrustPermission {
    pub trust: Arc<TrustStore>,
    pub broker: SharedSystemBroker,
    pub agent: String,
    pub chat: Option<Chat>,
}

#[async_trait]
impl ToolPermission for TrustPermission {
    async fn decide(&self, tool: &str, input: &Value) -> std::result::Result<(), String> {
        let (category, keys): (_, &[&str]) = match tool {
            "Bash" => (ActionCategory::Bash, &["command"]),
            "Write" | "Edit" | "MultiEdit" => (ActionCategory::FsWrite, &["file_path"]),
            "NotebookEdit" => (ActionCategory::FsWrite, &["notebook_path"]),
            _ => return Ok(()),
        };
        let action = keys
            .iter()
            .find_map(|key| input[*key].as_str())
            .unwrap_or_default();
        self.trust
            .authorize(
                &self.broker,
                &self.agent,
                self.chat.as_ref(),
                category,
                action,
            )
            .await
            .map_err(|error| error.to_string())
    }
}

fn trusted(agent: &str) -> TrustState {
    let mut state = TrustState::new(agent);
    for category in GATED {
        state.set_level(category, TrustLevel::Trusted);
    }
    state
}

fn noun(category: ActionCategory) -> &'static str {
    match category {
        ActionCategory::FsWrite => "file change",
        _ => "shell command",
    }
}

/// The text a trust level is judged on: the command, or the path being written.
pub fn action_of(category: ActionCategory, args: &Value) -> Option<String> {
    let keys: &[&str] = match category {
        ActionCategory::FsWrite => &["path"],
        _ => &["command", "cmd"],
    };
    keys.iter()
        .find_map(|key| args.get(*key).and_then(Value::as_str))
        .map(|text| text.trim().to_owned())
}

/// The pattern an approval can cover: a simple command's program, or a path's folder.
/// Anything that could chain or escape gets no pattern and is asked every time.
fn pattern_of(category: ActionCategory, action: &str) -> Option<String> {
    match category {
        ActionCategory::FsWrite => {
            let escapes = action.split('/').any(|part| part == "..");
            let (folder, _) = action.rsplit_once('/')?;
            (!escapes && !folder.is_empty()).then(|| format!("{folder}/**"))
        }
        _ => {
            let chained = action.contains(|c| ";&|<>`$(){}\\\n\r".contains(c));
            let program = action.split_whitespace().next()?;
            (!chained && !program.contains('=')).then(|| format!("{program} *"))
        }
    }
}

fn card(
    agent: &str,
    category: ActionCategory,
    level: TrustLevel,
    action: &str,
    pattern: Option<&str>,
    always: bool,
    promote: bool,
) -> InputRequestSpec {
    let name = humanize_agent_name(agent);
    let option = |label: String, value: &str| InputFieldOption {
        label,
        value: value.to_owned(),
    };
    let mut options = vec![option("Allow once".to_owned(), "allow")];
    if let (true, Some(pattern)) = (always, pattern) {
        options.push(option(format!("Always allow `{pattern}`"), "always"));
    }
    if promote {
        let label = match (level, category) {
            (TrustLevel::Untrusted, ActionCategory::FsWrite) => {
                format!("Allow, and ask {name} only about new folders from now on")
            }
            (TrustLevel::Untrusted, _) => {
                format!("Allow, and ask {name} only about new commands from now on")
            }
            (_, ActionCategory::FsWrite) => {
                format!("Allow, and stop asking {name} about file changes")
            }
            _ => format!("Allow, and stop asking {name} about shell commands"),
        };
        options.push(option(label, "promote"));
    }
    options.push(option("Deny".to_owned(), "deny"));
    let verb = match category {
        ActionCategory::FsWrite => "change a file",
        _ => "run a shell command",
    };
    InputRequestSpec {
        kind: InputRequestKind::Question,
        title: format!("{name} wants to {verb}"),
        description: Some(action.chars().take(600).collect()),
        submit_label: None,
        cancel_label: Some("Deny".to_owned()),
        fields: vec![InputFieldSpec {
            name: "decision".to_owned(),
            label: "Decision".to_owned(),
            description: None,
            field_type: InputFieldType::Select,
            required: true,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options,
        }],
    }
}
