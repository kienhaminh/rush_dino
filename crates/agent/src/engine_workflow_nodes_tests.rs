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
fn node_task_content_includes_the_output_schema_only_when_the_node_has_one() {
    let schema = json!({"type":"object","properties":{"recommendations":{"type":"string"}},"required":["recommendations"],"additionalProperties":false});
    let cases = [
        ("with an output schema", Some(schema)),
        ("free-form request", None),
    ];
    for (label, output_schema) in cases {
        let content = node_task_content(&node(output_schema.clone()), "Goal", &[], &json!({}));
        let content: serde_json::Value = serde_json::from_str(&content).unwrap();
        assert_eq!(
            content.get("outputSchema"),
            output_schema.as_ref(),
            "{label}"
        );
        if output_schema.is_some() {
            assert_eq!(content["inputSchema"], json!({"type":"object"}), "{label}");
            assert_eq!(content["instructions"], "Write three bullets.", "{label}");
        }
    }
}
