use std::collections::HashSet;

use serde_json::{json, Value};

use super::{
    parse_workflow_graph, ready_workflow_node_ids, validate_workflow_graph, WorkflowGraph,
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
    let serialized = serde_json::to_value(&graph).unwrap();
    assert!(serialized.get("input").is_none());
    assert!(serialized.get("inputSchema").is_none());
    assert!(serialized.get("edges").is_none());
    assert!(serialized["nodes"][0].get("function").is_none());
    assert!(serialized["nodes"][0].get("arguments").is_none());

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

fn typed_graph() -> Value {
    json!({
        "schemaVersion": 3,
        "objective": "Pass a typed result",
        "criteria": ["The result is retained"],
        "maxConcurrency": 1,
        "nodes": [
            {
                "id": "source",
                "capability": "function",
                "function": "json.identity",
                "arguments": {"value": 1},
                "instructions": "",
                "dependsOn": [],
                "inputs": [],
                "outputs": [],
                "inputSchema": {"type": "object"},
                "outputSchema": {"type": "object"},
                "timeoutSeconds": 60,
                "maxAttempts": 1
            },
            {
                "id": "sink",
                "capability": "function",
                "function": "json.identity",
                "arguments": {},
                "instructions": "",
                "dependsOn": ["source"],
                "inputs": [],
                "outputs": [],
                "inputSchema": {"type": "object"},
                "outputSchema": {"type": "object"},
                "timeoutSeconds": 60,
                "maxAttempts": 1
            }
        ],
        "edges": [
            {
                "from": "source",
                "to": "sink",
                "mappings": [{"fromPointer": "/value", "toPointer": "/value"}]
            }
        ]
    })
}

#[test]
fn v3_admission_rejects_unsupported_schemas_and_inconsistent_mappings() {
    let mut unsupported_schema = typed_graph();
    unsupported_schema["nodes"][0]["inputSchema"]["pattern"] = json!("^value");
    let mut inconsistent_dependency = typed_graph();
    inconsistent_dependency["nodes"][1]["dependsOn"] = json!([]);
    let mut invalid_pointer = typed_graph();
    invalid_pointer["edges"][0]["mappings"][0]["toPointer"] = json!("relative/path");

    for (case, graph, expected_code) in [
        (
            "unsupported schema keyword",
            unsupported_schema,
            "schema_keyword_unsupported",
        ),
        (
            "edge and dependency mismatch",
            inconsistent_dependency,
            "edge_dependency_mismatch",
        ),
        (
            "invalid mapping pointer",
            invalid_pointer,
            "json_pointer_invalid",
        ),
    ] {
        let diagnostics = parse_workflow_graph(graph.to_string().as_bytes()).unwrap_err();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == expected_code),
            "{case}: {diagnostics:?}"
        );
    }
}
