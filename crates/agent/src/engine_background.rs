use std::sync::Arc;

use rushdino_common::{AppError, Result};
use sqlx::Row;

use crate::{
    background_scope::BackgroundKind, engine::AgentEngine, engine_bootstrap::title_from,
    runtime::RunSnapshot, tool_registry::SessionToolContext,
};

impl AgentEngine {
    pub async fn start_background_action(
        self: &Arc<Self>,
        message: &str,
        title: Option<&str>,
        project_id: Option<&str>,
        kind: Option<&str>,
    ) -> Result<RunSnapshot> {
        if message.trim().is_empty() {
            return Err(AppError::Validation(
                "Background action requires a nonempty message".into(),
            ));
        }
        if let Some(project) = project_id {
            if kind.is_some() {
                return Err(AppError::Validation(
                    "A Project action takes no kind".into(),
                ));
            }
            let overrides = self
                .background
                .project_overrides(self.config.model_selection)
                .await?;
            return self
                .project_requests
                .enqueue_background(project, message, title, overrides)
                .await;
        }
        let kind = BackgroundKind::parse(kind.ok_or_else(|| {
            AppError::Validation("A general background action requires a kind".into())
        })?)?;
        if self.background_tooling(kind).pool_tools().is_empty() {
            return Err(AppError::Validation(format!(
                "No tool for a {} is enabled",
                kind.as_str()
            )));
        }
        let title = title
            .filter(|value| !value.trim().is_empty())
            .map(title_from)
            .unwrap_or_else(|| title_from(message));
        let conversation = self
            .conversation
            .create_background_conversation(title, kind.as_str())
            .await?;
        say_delegation_unavailable(&self.conversation, &conversation.id).await?;
        match self
            .submit_background_run(&conversation.id, &conversation.id, message)
            .await
        {
            Ok((run, _result)) => Ok(run),
            Err(error) => {
                sqlx::query("DELETE FROM conversations WHERE id=? AND NOT EXISTS (SELECT 1 FROM runtime_runs WHERE session_id=?)")
                    .bind(&conversation.id).bind(&conversation.id).execute(self.pool.as_ref()).await?;
                Err(error)
            }
        }
    }

    pub(crate) fn background_tooling(&self, kind: BackgroundKind) -> SessionToolContext {
        kind.tooling(&self.session_ctx)
    }

    /// The kind of a general background session; `None` for any other
    /// conversation, including a Project's session. A general session with
    /// no valid kind is an error, never a wider tool scope.
    pub(crate) async fn background_kind(
        &self,
        conversation_id: &str,
    ) -> Result<Option<BackgroundKind>> {
        let Some(row) =
            sqlx::query("SELECT source, project_id, background_kind FROM conversations WHERE id=?")
                .bind(conversation_id)
                .fetch_optional(self.pool.as_ref())
                .await?
        else {
            return Ok(None);
        };
        if row.try_get::<String, _>("source")? != "background"
            || row.try_get::<Option<String>, _>("project_id")?.is_some()
        {
            return Ok(None);
        }
        let kind: Option<String> = row.try_get("background_kind")?;
        match kind {
            Some(kind) => BackgroundKind::parse(&kind).map(Some),
            None => Err(AppError::Validation(
                "Background session has no action kind".into(),
            )),
        }
    }

    pub async fn list_background_actions(&self, limit: i64) -> Result<Vec<RunSnapshot>> {
        list_background_actions_in(self.pool.as_ref(), self.runtime.as_ref(), limit).await
    }
}

pub const DELEGATION_UNAVAILABLE: &str = "Delegation was not available.";

pub async fn say_delegation_unavailable(
    conversation: &crate::conversation::ConversationManager,
    conversation_id: &str,
) -> Result<()> {
    let id = format!("delegation-unavailable-{conversation_id}");
    let exists: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND conversation_id=?)",
    )
    .bind(&id)
    .bind(conversation_id)
    .fetch_one(conversation.pool().as_ref())
    .await?;
    if exists == 0 {
        let message = rushdino_common::models::Message::new(
            id,
            rushdino_common::models::Role::Assistant,
            DELEGATION_UNAVAILABLE.to_owned(),
        );
        conversation.save_message(conversation_id, &message).await?;
    }
    Ok(())
}

pub(crate) async fn list_background_actions_in(
    pool: &sqlx::SqlitePool,
    runtime: &crate::runtime::AgentRuntime,
    limit: i64,
) -> Result<Vec<RunSnapshot>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM runtime_runs r \
         LEFT JOIN conversations c ON c.id=r.session_id \
         WHERE (c.owner_id='local' AND c.kind='user' AND c.source='background') \
            OR r.parent_session_id IS NOT NULL \
            OR c.parent_id IS NOT NULL \
            OR r.source LIKE 'tool:%' \
         ORDER BY r.created_at DESC, r.id DESC \
         LIMIT ?",
    )
    .bind(limit.clamp(1, 200))
    .fetch_all(pool)
    .await?;
    let mut runs = Vec::with_capacity(ids.len());
    for id in ids {
        let mut snapshot = runtime.get_run(&id).await?;
        if let Some(parent_id) = &snapshot.parent_session_id {
            let parent_title: Option<String> =
                if parent_id == rushdino_common::models::DESKTOP_CONVERSATION_ID {
                    Some("Desktop Chat".to_owned())
                } else {
                    sqlx::query_scalar("SELECT title FROM conversations WHERE id = ?")
                        .bind(parent_id)
                        .fetch_optional(pool)
                        .await
                        .ok()
                        .flatten()
                };
            snapshot.parent_title = parent_title;
        }
        runs.push(snapshot);
    }
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::db::run_migrations;
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::SqlitePool;
    use std::str::FromStr;

    async fn make_test_pool() -> Arc<SqlitePool> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
        run_migrations(&pool).await.unwrap();
        pool
    }

    struct ParentTitleCase {
        label: &'static str,
        parent_conversation: Option<&'static str>,
        child_id: &'static str,
        child_title: &'static str,
        run_id: &'static str,
        parent_session_id: &'static str,
        parent_run_id: Option<&'static str>,
        expected_title: &'static str,
    }

    #[tokio::test]
    async fn list_background_actions_returns_child_runs_with_their_parent_title() {
        use crate::session_hook::{ChildRunStartParams, ToolSessionHook};

        let cases = [
            ParentTitleCase {
                label: "stored parent conversation",
                parent_conversation: Some(
                    "INSERT INTO conversations (id, title, created_at, updated_at, kind, owner_id, source) \
                     VALUES ('parent-s1', 'Main Investigation', '2026-10-06T12:00:00Z', '2026-10-06T12:00:00Z', 'user', 'local', 'desktop')",
                ),
                child_id: "child-s1",
                child_title: "Specialist Subtask",
                run_id: "run-sub-1",
                parent_session_id: "parent-s1",
                parent_run_id: Some("run-main"),
                expected_title: "Main Investigation",
            },
            ParentTitleCase {
                label: "desktop parent",
                parent_conversation: None,
                child_id: "child-s2",
                child_title: "Child Task",
                run_id: "run-sub-2",
                parent_session_id: rushdino_common::models::DESKTOP_CONVERSATION_ID,
                parent_run_id: None,
                expected_title: "Desktop Chat",
            },
        ];

        for case in cases {
            let label = case.label;
            let pool = make_test_pool().await;
            let runtime = Arc::new(crate::runtime::AgentRuntime::new(pool.clone()));
            if let Some(insert) = case.parent_conversation {
                sqlx::query(insert).execute(pool.as_ref()).await.unwrap();
            }
            let parent_id = case.parent_conversation.map(|_| case.parent_session_id);
            sqlx::query(
                "INSERT INTO conversations (id, title, created_at, updated_at, kind, owner_id, source, parent_id) \
                 VALUES (?, ?, '2026-10-06T12:01:00Z', '2026-10-06T12:01:00Z', 'agent', 'local', 'agent', ?)",
            )
            .bind(case.child_id)
            .bind(case.child_title)
            .bind(parent_id)
            .execute(pool.as_ref())
            .await
            .unwrap();

            let hook = crate::session_hook::RuntimeSessionHook::new(pool.clone());
            hook.on_child_run_started(ChildRunStartParams {
                run_id: case.run_id,
                child_session_id: case.child_id,
                title: case.child_title,
                input_text: "Task input",
                parent_session_id: Some(case.parent_session_id),
                parent_run_id: case.parent_run_id,
                source: "tool:delegate",
            })
            .await
            .unwrap();

            let actions = list_background_actions_in(pool.as_ref(), runtime.as_ref(), 10)
                .await
                .unwrap();
            assert_eq!(actions.len(), 1, "{label}");
            let action = &actions[0];
            assert_eq!(action.id, case.run_id, "{label}");
            assert_eq!(
                action.parent_session_id.as_deref(),
                Some(case.parent_session_id),
                "{label}"
            );
            assert_eq!(
                action.parent_run_id.as_deref(),
                case.parent_run_id,
                "{label}"
            );
            assert_eq!(
                action.parent_title.as_deref(),
                Some(case.expected_title),
                "{label}"
            );
        }
    }
}
