use async_trait::async_trait;
use rushdino_agent::{
    AgentRuntime, InputRequest, InputRequestResult, UserInputBroker,
};
use rushdino_common::Result;

use crate::input_request_gate::InputRequestGate;

use super::LocalSystemBroker;

#[async_trait]
impl UserInputBroker for LocalSystemBroker {
    async fn discard_run_decisions(&self, run_id: &str) -> Result<()> {
        self.input_request_gate.discard_for_run(run_id);
        Ok(())
    }

    async fn withdraw_user_input(&self, request_id: &str) -> Result<()> {
        if self.input_request_gate.has_pending(request_id) {
            let _ = self
                .input_request_gate
                .resolve(request_id, InputRequestResult::cancelled());
        }
        Ok(())
    }

    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        ask(&self.input_request_gate, &self.runtime, request).await
    }
}

/// Puts a question to the user and waits for the answer; the run shows as awaiting input.
async fn ask(
    gate: &InputRequestGate,
    runtime: &AgentRuntime,
    request: InputRequest,
) -> Result<InputRequestResult> {
    if let Some(run_id) = request.run_id.as_deref() {
        let _ = runtime
            .mark_awaiting_input(run_id, "request_user_input")
            .await;
    }

    let run_id = request.run_id.clone();
    let result = gate.request_input(request).await;
    if let Some(run_id) = run_id.as_deref() {
        let status = result
            .as_ref()
            .map(|r| r.status.clone())
            .unwrap_or(rushdino_agent::InputRequestStatus::Cancelled);
        let _ = runtime.record_input_resolution(run_id, status).await;
    }

    result
}
