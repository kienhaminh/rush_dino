use super::*;
use rushdino_common::orchestration::WorkflowGraphCapability;
use serde_json::json;

fn node(output_schema: Option<serde_json::Value>) -> WorkflowNode {
    WorkflowNode {
        id: "recommend".into(),
        capability: WorkflowGraphCapability::Agent,
        agent_id: None,
        instructions: "Write three bullets.".into(),
        depends_on: vec![],
        inputs: vec![],
        outputs: vec![],
        timeout_seconds: 60,
        max_attempts: 1,
        covers: vec![],
        function: None,
        script: None,
        validator: None,
        input_schema: Some(json!({"type":"object"})),
        output_schema,
        arguments: json!({}),
    }
}

#[test]
fn the_node_sees_the_output_schema_it_must_match() {
    let schema = json!({"type":"object","properties":{"recommendations":{"type":"string"}},"required":["recommendations"],"additionalProperties":false});
    let content = node_task_content(&node(Some(schema.clone())), "Goal", &[], &json!({}));
    let content: serde_json::Value = serde_json::from_str(&content).unwrap();
    assert_eq!(content["outputSchema"], schema);
    assert_eq!(content["inputSchema"], json!({"type":"object"}));
    assert_eq!(content["instructions"], "Write three bullets.");
}

#[test]
fn nodes_without_a_schema_keep_their_free_form_request() {
    let content = node_task_content(&node(None), "Goal", &[], &json!({}));
    let content: serde_json::Value = serde_json::from_str(&content).unwrap();
    assert!(content.get("outputSchema").is_none());
}
