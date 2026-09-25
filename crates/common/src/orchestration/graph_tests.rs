use std::collections::HashSet;

use serde_json::{json, Value};

use super::{
    parse_workflow_graph, ready_workflow_node_ids, validate_workflow_graph, workflow_graph_digest,
    workflow_graph_schema, WorkflowGraph,
};

fn fork_join() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Prepare a short research summary",
        "criteria": ["Use the supplied sources", "Include a conclusion"],
        "maxConcurrency": 2,
        "nodes": [
            {
                "id": "collect",
                "capability": "agent",
                "instructions": "Collect evidence from the supplied sources.",
                "dependsOn": [],
                "inputs": [],
                "outputs": ["source-notes"],
                "timeoutSeconds": 120,
                "maxAttempts": 2
            },
            {
                "id": "left",
                "capability": "agent",
                "agentId": "researcher",
                "instructions": "Summarize the first half of the evidence.",
                "dependsOn": ["collect"],
                "inputs": ["source-notes"],
                "outputs": ["left-summary"],
                "timeoutSeconds": 120,
                "maxAttempts": 2
            },
            {
                "id": "right",
                "capability": "agent",
                "instructions": "Summarize the second half of the evidence.",
                "dependsOn": ["collect"],
                "inputs": ["source-notes"],
                "outputs": ["right-summary"],
                "timeoutSeconds": 120,
                "maxAttempts": 2
            },
            {
                "id": "synthesize",
                "capability": "agent",
                "instructions": "Combine both summaries and check the criteria.",
                "dependsOn": ["left", "right"],
                "inputs": ["left-summary", "right-summary"],
                "outputs": ["final-summary"],
                "timeoutSeconds": 180,
                "maxAttempts": 1
            }
        ]
    })
}

fn parse(value: &Value) -> WorkflowGraph {
    parse_workflow_graph(value.to_string().as_bytes()).unwrap()
}

fn codes(value: &Value) -> Vec<&'static str> {
    parse_workflow_graph(value.to_string().as_bytes())
        .err()
        .unwrap_or_default()
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn fork_join_graph_is_valid_and_ready_nodes_are_bounded() {
    let graph = parse(&fork_join());
    assert!(validate_workflow_graph(&graph).is_ok());

    let completed = HashSet::new();
    assert_eq!(ready_workflow_node_ids(&graph, &completed), ["collect"]);
    let completed = HashSet::from(["collect".to_owned()]);
    assert_eq!(
        ready_workflow_node_ids(&graph, &completed),
        ["left", "right"]
    );
    let completed = HashSet::from(["collect".to_owned(), "left".to_owned(), "right".to_owned()]);
    assert_eq!(ready_workflow_node_ids(&graph, &completed), ["synthesize"]);
}

#[test]
fn cycles_duplicate_ids_and_dangling_references_are_rejected() {
    let mut graph = fork_join();
    graph["nodes"][0]["dependsOn"] = json!(["synthesize"]);
    assert!(codes(&graph).contains(&"dependency_cycle"));

    let mut graph = fork_join();
    graph["nodes"][1]["id"] = json!("collect");
    assert!(codes(&graph).contains(&"node_id_duplicate"));

    let mut graph = fork_join();
    graph["nodes"][3]["dependsOn"] = json!(["missing-node"]);
    assert!(codes(&graph).contains(&"dependency_missing"));
}

#[test]
fn inputs_must_resolve_to_unique_outputs_from_dependency_ancestors() {
    let mut graph = fork_join();
    graph["nodes"][3]["inputs"] = json!(["unknown-output"]);
    assert!(codes(&graph).contains(&"input_output_missing"));

    let mut graph = fork_join();
    graph["nodes"][3]["dependsOn"] = json!(["left"]);
    assert!(codes(&graph).contains(&"input_not_dependency_ancestor"));

    let mut graph = fork_join();
    graph["nodes"][2]["outputs"] = json!(["left-summary"]);
    assert!(codes(&graph).contains(&"output_id_duplicate"));
}

#[test]
fn per_node_inputs_and_total_serialized_size_are_bounded() {
    let mut graph = fork_join();
    graph["nodes"][1]["inputs"] = json!((0..65)
        .map(|index| format!("input-{index}"))
        .collect::<Vec<_>>());
    assert!(codes(&graph).contains(&"graph_size_exceeded"));

    let oversized = format!(
        "{{\"schemaVersion\":2,\"objective\":\"{}\"}}",
        "x".repeat(65_536)
    );
    let diagnostics = parse_workflow_graph(oversized.as_bytes()).unwrap_err();
    assert_eq!(diagnostics[0].code, "graph_size_exceeded");
}

#[test]
fn typed_graph_digest_ignores_source_json_key_order() {
    let graph = parse(&fork_join());
    let reordered = r#"{
      "nodes": [
        {"maxAttempts":2,"timeoutSeconds":120,"outputs":["source-notes"],"inputs":[],"dependsOn":[],"instructions":"Collect evidence from the supplied sources.","capability":"agent","id":"collect"},
        {"maxAttempts":2,"timeoutSeconds":120,"outputs":["left-summary"],"inputs":["source-notes"],"dependsOn":["collect"],"instructions":"Summarize the first half of the evidence.","agentId":"researcher","capability":"agent","id":"left"},
        {"maxAttempts":2,"timeoutSeconds":120,"outputs":["right-summary"],"inputs":["source-notes"],"dependsOn":["collect"],"instructions":"Summarize the second half of the evidence.","capability":"agent","id":"right"},
        {"maxAttempts":1,"timeoutSeconds":180,"outputs":["final-summary"],"inputs":["left-summary","right-summary"],"dependsOn":["left","right"],"instructions":"Combine both summaries and check the criteria.","capability":"agent","id":"synthesize"}
      ],
      "maxConcurrency": 2,
      "criteria": ["Use the supplied sources", "Include a conclusion"],
      "objective": "Prepare a short research summary",
      "schemaVersion": 2
    }"#;
    let reordered = parse_workflow_graph(reordered.as_bytes()).unwrap();
    assert_eq!(
        workflow_graph_digest(&graph).unwrap(),
        workflow_graph_digest(&reordered).unwrap()
    );
}

#[test]
fn json_schema_exposes_only_agent_capability_and_strict_fields() {
    let schema = workflow_graph_schema();
    assert_eq!(schema["properties"]["schemaVersion"]["const"], json!(2));
    assert_eq!(
        schema["properties"]["nodes"]["items"]["properties"]["capability"]["const"],
        json!("agent")
    );
    assert_eq!(schema["additionalProperties"], json!(false));
}

#[test]
fn completion_criteria_must_be_present_and_distinct() {
    let mut graph: WorkflowGraph = serde_json::from_value(fork_join()).unwrap();
    graph.criteria.clear();
    assert!(validate_workflow_graph(&graph)
        .unwrap_err()
        .iter()
        .any(|d| d.code == "criteria_required"));
    graph.criteria = vec!["A result".into(), "A result".into()];
    assert!(validate_workflow_graph(&graph)
        .unwrap_err()
        .iter()
        .any(|d| d.code == "criterion_duplicate"));
}
