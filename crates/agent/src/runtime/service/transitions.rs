use rushdino_common::Result;

use crate::runtime::{
    store::{FieldUpdate, RunPatch},
    RunSnapshot, RunState,
};
use crate::system_broker::InputRequestStatus;

use super::AgentRuntime;

impl AgentRuntime {
    pub async fn mark_running(&self, run_id: &str, message: &str) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(RunState::Running),
                    queue_position: FieldUpdate::Clear,
                    set_started_at: true,
                    event_type: Some("running".to_owned()),
                    event_message: Some(message.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }

    pub async fn mark_tool_started(
        &self,
        run_id: &str,
        tool_name: &str,
        message: Option<String>,
    ) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    active_tool: FieldUpdate::Set(tool_name.to_owned()),
                    event_type: Some("tool_started".to_owned()),
                    event_message: message,
                    event_tool_name: Some(tool_name.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }

    pub async fn mark_tool_finished(
        &self,
        run_id: &str,
        tool_name: &str,
        is_error: bool,
        message: String,
    ) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    active_tool: FieldUpdate::Clear,
                    event_type: Some(if is_error {
                        "tool_failed".to_owned()
                    } else {
                        "tool_finished".to_owned()
                    }),
                    event_message: Some(message),
                    event_tool_name: Some(tool_name.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }

    pub async fn mark_awaiting_input(&self, run_id: &str, tool_name: &str) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(RunState::AwaitingInput),
                    active_tool: FieldUpdate::Set(tool_name.to_owned()),
                    event_type: Some("input_requested".to_owned()),
                    event_message: Some(format!(
                        "Run is waiting for user input before `{tool_name}` can continue."
                    )),
                    event_tool_name: Some(tool_name.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }

    pub async fn record_input_resolution(
        &self,
        run_id: &str,
        status: InputRequestStatus,
    ) -> Result<RunSnapshot> {
        let current = self.store.get_run(run_id).await?;
        let was_aborted = current.abort_requested || current.state == RunState::Aborted;
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(if was_aborted {
                        RunState::Aborted
                    } else {
                        RunState::Running
                    }),
                    active_tool: if was_aborted {
                        FieldUpdate::Clear
                    } else {
                        FieldUpdate::Keep
                    },
                    set_completed_at: was_aborted,
                    event_type: Some(if was_aborted {
                        "aborted".to_owned()
                    } else {
                        match status {
                            InputRequestStatus::Submitted => "input_submitted".to_owned(),
                            InputRequestStatus::Cancelled => "input_cancelled".to_owned(),
                        }
                    }),
                    event_message: Some(if was_aborted {
                        "Run aborted while input was pending.".to_owned()
                    } else {
                        match status {
                            InputRequestStatus::Submitted => {
                                "User submitted the requested input.".to_owned()
                            }
                            InputRequestStatus::Cancelled => {
                                "User cancelled the requested input.".to_owned()
                            }
                        }
                    }),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }

    pub async fn set_summary(&self, run_id: &str, summary: &str) -> Result<()> {
        self.store.set_summary(run_id, summary).await
    }

    pub async fn mark_completed(&self, run_id: &str, output_text: &str) -> Result<RunSnapshot> {
        let current = self.store.get_run(run_id).await?;
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(if current.abort_requested {
                        RunState::Aborted
                    } else {
                        RunState::Completed
                    }),
                    output_text: FieldUpdate::Set(output_text.to_owned()),
                    active_tool: FieldUpdate::Clear,
                    set_completed_at: true,
                    event_type: Some(if current.abort_requested {
                        "aborted".to_owned()
                    } else {
                        "completed".to_owned()
                    }),
                    event_message: Some(if current.abort_requested {
                        "Run output was discarded because an abort was requested.".to_owned()
                    } else {
                        "Run completed successfully.".to_owned()
                    }),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.retire_run_token(run_id, snapshot.state == RunState::Aborted);
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }

    pub async fn mark_failed(&self, run_id: &str, error: &str) -> Result<RunSnapshot> {
        let current = self.store.get_run(run_id).await?;
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(if current.abort_requested {
                        RunState::Aborted
                    } else {
                        RunState::Failed
                    }),
                    active_tool: FieldUpdate::Clear,
                    error: FieldUpdate::Set(error.to_owned()),
                    set_completed_at: true,
                    event_type: Some(if current.abort_requested {
                        "aborted".to_owned()
                    } else {
                        "failed".to_owned()
                    }),
                    event_message: Some(if current.abort_requested {
                        "Run was aborted before the failing work was committed.".to_owned()
                    } else {
                        error.to_owned()
                    }),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.retire_run_token(run_id, snapshot.state == RunState::Aborted);
        self.notify_run_snapshot(&snapshot).await;
        Ok(snapshot)
    }
}
