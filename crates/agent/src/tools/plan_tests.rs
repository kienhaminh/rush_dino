use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{with_tool_call_id, PlanTool};
use crate::{
    system_broker::{
        InputRequest, InputRequestResult, PlanToolContext, ShellExecRequest, ShellExecResult,
        SystemBroker,
    },
    tool_registry::Tool,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

#[derive(Default)]
struct MockBroker {
    plan_calls: Mutex<Vec<(PlanToolContext, Value)>>,
}

#[async_trait]
impl SystemBroker for MockBroker {
    async fn execute_shell(&self, _request: ShellExecRequest) -> Result<ShellExecResult> {
        Err(AppError::Agent("unexpected shell request".to_owned()))
    }

    async fn request_user_input(&self, _request: InputRequest) -> Result<InputRequestResult> {
        Err(AppError::Agent("unexpected input request".to_owned()))
    }

    async fn plan(&self, context: PlanToolContext, args: Value) -> Result<Value> {
        self.plan_calls.lock().unwrap().push((context, args));
        Ok(json!({"receipt": "receipt-1", "state": "draft"}))
    }

    async fn resolve_secrets(&self, input: String) -> String {
        input
    }
}

fn context(delegation_depth: u8) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: Some("session-1".to_owned()),
        conversation_id: Some("conversation-1".to_owned()),
        run_id: Some("run-1".to_owned()),
        delegation_depth,
        workspace_override: None,
        root_run_id: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

#[tokio::test]
async fn forwards_supported_actions_with_context_identity_and_structured_result() {
    let broker = Arc::new(MockBroker::default());
    let tool = PlanTool::new(broker.clone());
    let cases = [
        json!({
            "action": "create",
            "graph": {
                "schemaVersion": 2,
                "objective": "Prepare a launch brief",
                "criteria": ["Brief includes sources"],
                "nodes": [],
                "maxConcurrency": 1
            }
        }),
        json!({"action": "nodes", "planId": "plan-1"}),
        json!({"action": "node_attempts", "planId": "plan-1", "nodeId": "collect", "limit": 10}),
        json!({"action": "events", "planId": "plan-1", "cursor": 3, "limit": 50}),
    ];

    for args in &cases {
        let output = with_tool_execution_context(
            context(0),
            with_tool_call_id("provider-call-17".to_owned(), tool.execute(args.clone())),
        )
        .await
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&output).unwrap(),
            json!({"receipt": "receipt-1", "state": "draft"})
        );
    }

    let calls = broker.plan_calls.lock().unwrap();
    assert_eq!(calls.len(), cases.len());
    for (index, args) in cases.iter().enumerate() {
        assert_eq!(
            calls[index].0,
            PlanToolContext {
                conversation_id: "conversation-1".to_owned(),
                run_id: "run-1".to_owned(),
                tool_call_id: "provider-call-17".to_owned(),
            }
        );
        assert_eq!(&calls[index].1, args);
    }
}

#[tokio::test]
async fn rejects_missing_or_delegated_execution_provenance_before_broker_call() {
    let broker = Arc::new(MockBroker::default());
    let tool = PlanTool::new(broker.clone());
    let args = json!({"action": "list"});

    let missing_context = tool.execute(args.clone()).await.unwrap_err();
    assert!(missing_context
        .to_string()
        .contains("trusted conversation and run context"));

    let delegated = with_tool_execution_context(
        context(1),
        with_tool_call_id("delegated-call".to_owned(), tool.execute(args.clone())),
    )
    .await
    .unwrap_err();
    assert!(delegated.to_string().contains("delegated agents"));

    let missing_call_id = with_tool_execution_context(context(0), tool.execute(args))
        .await
        .unwrap_err();
    assert!(missing_call_id
        .to_string()
        .contains("provider tool-call identity"));
    assert!(broker.plan_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn rejects_invalid_arguments_before_broker_call() {
    let broker = Arc::new(MockBroker::default());
    let tool = PlanTool::new(broker.clone());
    let cases = [
        (
            json!({"action": "create", "actorId": "operator", "graph": {}}),
            "unknown plan argument: actorId",
        ),
        (
            json!({"action": "node_attempts", "planId": "plan-1"}),
            "nodeId is required",
        ),
        (
            json!({"action": "events", "planId": "plan-1", "limit": 101}),
            "between 1 and 100",
        ),
        (
            json!({"action": "nodes", "planId": "plan-1", "graph": {}}),
            "unknown plan argument: graph",
        ),
    ];

    for (index, (args, expected)) in cases.iter().enumerate() {
        let error = with_tool_execution_context(
            context(0),
            with_tool_call_id(format!("call-{index}"), tool.execute(args.clone())),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains(expected),
            "case {index}: {error}"
        );
    }
    assert!(broker.plan_calls.lock().unwrap().is_empty());
}
