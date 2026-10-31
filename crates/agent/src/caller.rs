//! Who runs a `rushdino` CLI command from an agent's `bash`: the shell carries the agent's run
//! context in `RUSHDINO_CALLER`, the CLI forwards it as a header, and the server runs the
//! command's tool as that agent (ADR 0045). It attributes work; it grants nothing the signed
//! CLI could not already do.
use serde::{Deserialize, Serialize};

use crate::{
    project_scope::{self, ProjectScope},
    tools::bash::{RootChat, ToolExecutionContext},
};

/// The environment variable the agent's shell sets.
pub const CALLER_ENV: &str = "RUSHDINO_CALLER";
/// The request header the CLI forwards it in.
pub const CALLER_HEADER: &str = "x-rushdino-caller";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default)]
    pub depth: u8,
}

impl Caller {
    /// The caller of the tool running now, if it runs inside an agent's turn.
    pub fn current() -> Option<Self> {
        let context = crate::tools::bash::current_tool_execution_context()?;
        if context.actor_id.is_empty() {
            return None;
        }
        let project =
            project_scope::current().and_then(|scope| scope.project_id().map(str::to_owned));
        let (root_session, root_conversation) = context
            .root_chat
            .map(|root| (root.session_id, Some(root.conversation_id)))
            .unwrap_or_default();
        Some(Self {
            actor: context.actor_id,
            session: context.session_id,
            conversation: context.conversation_id,
            run: context.run_id,
            root_run: context.root_run_id,
            root_session,
            root_conversation,
            project,
            depth: context.delegation_depth,
        })
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("caller serializes")
    }

    /// Reads a forwarded header; anything malformed or without an actor is no caller.
    pub fn decode(value: &str) -> Option<Self> {
        serde_json::from_str::<Self>(value)
            .ok()
            .filter(|caller| !caller.actor.trim().is_empty())
    }

    pub fn scope(&self) -> ProjectScope {
        project_scope::of_conversation(self.project.clone())
    }

    pub fn context(&self) -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: self.actor.clone(),
            session_id: self.session.clone(),
            conversation_id: self.conversation.clone(),
            run_id: self.run.clone(),
            delegation_depth: self.depth,
            workspace_override: None,
            root_run_id: self.root_run.clone(),
            root_chat: self
                .root_conversation
                .clone()
                .map(|conversation_id| RootChat {
                    session_id: self.root_session.clone(),
                    conversation_id,
                }),
            parent_context: None,
            ws_event_tx: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_caller_round_trips_through_the_shell_and_back() {
        let context = ToolExecutionContext {
            actor_id: "bronto".into(),
            session_id: Some("s1".into()),
            conversation_id: Some("inbox-bronto@desktop".into()),
            run_id: Some("r1".into()),
            delegation_depth: 1,
            workspace_override: None,
            root_run_id: Some("root".into()),
            root_chat: Some(RootChat {
                session_id: Some("s0".into()),
                conversation_id: "desktop".into(),
            }),
            parent_context: None,
            ws_event_tx: None,
        };
        let caller = crate::tools::bash::with_tool_execution_context(
            context,
            project_scope::within(Some(ProjectScope::Project("p1".into())), async {
                Caller::current()
            }),
        )
        .await
        .unwrap();
        let decoded = Caller::decode(&caller.encode()).unwrap();
        assert_eq!(decoded, caller);
        assert_eq!(decoded.project.as_deref(), Some("p1"));
        let back = decoded.context();
        assert_eq!(back.actor_id, "bronto");
        assert_eq!(back.root_chat.unwrap().conversation_id, "desktop");
        assert!(Caller::decode(r#"{"actor":" "}"#).is_none());
        assert!(Caller::decode("not json").is_none());
    }
}
