//! Trusted policy snapshot and immutable Git base for a newly admitted Work.
use super::{OrchestrationService, PilotApiError};
use axum::http::StatusCode;
use rushdino_common::{orchestration::CreateWorkCommand, PilotBudget};
use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};

pub(super) struct Admission {
    pub snapshot: Value,
    pub budget: PilotBudget,
    pub base_commit: String,
}

impl OrchestrationService {
    pub(super) async fn admit_policy(
        &self,
        command: &CreateWorkCommand,
    ) -> Result<Admission, PilotApiError> {
        self.require_work_authority()?;
        if command.schema_version != 1 {
            return Err(PilotApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "unsupported_schema_version",
                "Only Work schema version 1 is supported.",
            ));
        }
        if command.expected_work_version != 0 || command.expected_revision_id.is_some() {
            return Err(PilotApiError::new(
                StatusCode::CONFLICT,
                "stale_work_version",
                "Create requires expectedWorkVersion 0 and expectedRevisionId null.",
            ));
        }
        let pilot = self.pilot.as_ref().ok_or_else(invalid_profile)?;
        let workspace = pilot
            .workspaces
            .iter()
            .find(|w| w.id == command.workspace_profile_id)
            .ok_or_else(invalid_profile)?;
        if workspace.scope_id != command.scope_profile_id
            || workspace.budget_id != command.budget_profile_id
            || !workspace.allowed_base_refs.contains(&command.base_ref)
        {
            return Err(invalid_profile());
        }
        let scope = pilot
            .scopes
            .iter()
            .find(|s| s.id == workspace.scope_id)
            .ok_or_else(invalid_profile)?;
        let budget = pilot
            .budgets
            .iter()
            .find(|b| b.id == workspace.budget_id)
            .ok_or_else(invalid_profile)?
            .clone();
        let root = tokio::fs::canonicalize(&workspace.root)
            .await
            .map_err(|_| invalid_profile())?;
        if root != workspace.root {
            return Err(invalid_profile());
        }
        // Fixed Git metadata command, with no user hooks, inherited Git settings or credentials.
        // This does not launch an executor or interpret a shell command.
        let mut git = tokio::process::Command::new("git");
        git.current_dir(root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{}^{{commit}}", command.base_ref),
            ])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(5), git.output())
            .await
            .map_err(|_| base_unavailable())?
            .map_err(|_| base_unavailable())?;
        let base_commit = String::from_utf8(output.stdout)
            .map_err(|_| base_unavailable())?
            .trim()
            .to_owned();
        if !output.status.success()
            || ![40, 64].contains(&base_commit.len())
            || !base_commit.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(base_unavailable());
        }
        let connections: Vec<_> = workspace
            .connection_profile_ids
            .iter()
            .filter_map(|id| pilot.connection_profiles.iter().find(|p| p.id() == id))
            .collect();
        let snapshot = json!({"schemaVersion":1,"workspace":workspace,"scope":scope,"budget":budget,"connections":connections,"baseCommit":base_commit});
        Ok(Admission {
            snapshot,
            budget,
            base_commit,
        })
    }
}
fn invalid_profile() -> PilotApiError {
    PilotApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "work_profile_invalid",
        "Select the configured workspace, linked scope/budget and an allowed base ref.",
    )
}
fn base_unavailable() -> PilotApiError {
    PilotApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "work_base_unavailable",
        "The approved base ref must resolve to a local commit.",
    )
}
