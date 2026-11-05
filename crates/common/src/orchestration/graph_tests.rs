use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    WorkflowGraph, parse_workflow_graph, ready_workflow_node_ids, validate_workflow_graph,
};

fn script_node(id: &str, depends_on: &[&str]) -> Value {
    json!({
        "id": id,
        "capability": "script",
        "script": {"source": "return {};"},
        "validator": {"source": "return await validateNode();", "criteria": ["The node output is ready."]},
        "instructions": format!("Run the {id} step."),
        "dependsOn": depends_on,
        "inputs": [],
        "outputs": [],
        "inputSchema": {"type": "object"},
        "outputSchema": {"type": "object"},
        "arguments": {},
        "timeoutSeconds": 120,
        "maxAttempts": 2
    })
}

fn fork_join() -> Value {
    let criteria = json!(["Use the supplied sources", "Include a conclusion"]);
    json!({
        "schemaVersion": 4,
        "objective": "Prepare a short research summary",
        "criteria": criteria,
        "validator": {"source": "return await validateWorkflow();", "criteria": criteria},
        "maxConcurrency": 2,
        "nodes": [
            script_node("collect", &[]),
            script_node("left", &["collect"]),
            script_node("right", &["collect"]),
            script_node("synthesize", &["left", "right"])
        ],
        "edges": [
            {"from": "collect", "to": "left", "mappings": []},
            {"from": "collect", "to": "right", "mappings": []},
            {"from": "left", "to": "synthesize", "mappings": []},
            {"from": "right", "to": "synthesize", "mappings": []}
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
    assert!(serialized["nodes"][0].get("function").is_none());
    assert!(serialized["nodes"][0].get("agentId").is_none());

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
    graph["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "synthesize", "to": "collect", "mappings": []}));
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
    graph["nodes"][1]["dependsOn"] = json!(
        (0..65)
            .map(|index| format!("node-{index}"))
            .collect::<Vec<_>>()
    );
    assert!(codes(&graph).contains(&"graph_size_exceeded"));

    let oversized = format!(
        "{{\"schemaVersion\":4,\"objective\":\"{}\"}}",
        "x".repeat(65_536)
    );
    let diagnostics = parse_workflow_graph(oversized.as_bytes()).unwrap_err();
    assert_eq!(diagnostics[0].code, "graph_size_exceeded");
}

#[test]
fn completion_criteria_must_be_present_and_distinct() {
    let mut graph: WorkflowGraph = serde_json::from_value(fork_join()).unwrap();
    graph.criteria.clear();
    assert!(
        validate_workflow_graph(&graph)
            .unwrap_err()
            .iter()
            .any(|d| d.code == "criteria_required")
    );
    graph.criteria = vec!["A result".into(), "A result".into()];
    assert!(
        validate_workflow_graph(&graph)
            .unwrap_err()
            .iter()
            .any(|d| d.code == "criterion_duplicate")
    );
}

fn retired_graphs() -> [(u32, Value); 2] {
    let content_only = json!({
        "schemaVersion": 2,
        "objective": "Summarize the notes",
        "criteria": ["A summary exists"],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "write",
            "capability": "agent",
            "instructions": "Write the summary.",
            "dependsOn": [],
            "inputs": [],
            "outputs": ["summary"],
            "timeoutSeconds": 60,
            "maxAttempts": 1
        }]
    });
    let typed = json!({
        "schemaVersion": 3,
        "objective": "Read a document",
        "criteria": ["The document is read"],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "read",
            "capability": "function",
            "function": "library.read",
            "arguments": {"path": "notes.md"},
            "instructions": "",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "inputSchema": {"type": "object"},
            "outputSchema": {"type": "object"},
            "timeoutSeconds": 60,
            "maxAttempts": 1
        }],
        "edges": []
    });
    [(2, content_only), (3, typed)]
}

#[test]
fn retired_schema_versions_are_refused_at_admission() {
    for (version, value) in retired_graphs() {
        assert_eq!(
            codes(&value),
            ["graph_schema_retired"],
            "schemaVersion {version}"
        );
        let graph: WorkflowGraph = serde_json::from_value(value).unwrap();
        let diagnostics = validate_workflow_graph(&graph).unwrap_err();
        assert_eq!(diagnostics.len(), 1, "schemaVersion {version}");
        assert_eq!(diagnostics[0].code, "graph_schema_retired");
        assert_eq!(diagnostics[0].path, "graph.schemaVersion");
        assert!(
            diagnostics[0]
                .to_string()
                .contains("author a schemaVersion 4 graph")
        );
        assert!(super::validate_workflow_template(&graph).is_err());
    }
}

#[test]
fn legacy_io_diagnostic_explains_the_typed_dataflow_repair() {
    let mut legacy_io = fork_join();
    legacy_io["nodes"][0]["outputs"] = json!(["value"]);

    let diagnostics = parse_workflow_graph(legacy_io.to_string().as_bytes()).unwrap_err();
    let rendered: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();

    assert!(
        rendered.iter().any(|message| {
            message.starts_with("legacy_io_requires_v2 at graph.nodes[0]")
                && message.contains("`inputs: []` and `outputs: []`")
                && message.contains("edges")
        }),
        "{rendered:?}"
    );
}

#[test]
fn diagnostics_without_a_repair_hint_render_code_and_path() {
    let mut unsupported_schema = fork_join();
    unsupported_schema["nodes"][0]["inputSchema"]["pattern"] = json!("^value");

    let diagnostics = parse_workflow_graph(unsupported_schema.to_string().as_bytes()).unwrap_err();

    assert!(diagnostics.iter().any(|diagnostic| diagnostic.to_string()
        == "schema_keyword_unsupported at graph.nodes[0].inputSchema.pattern"));
}

fn script_graph() -> Value {
    json!({
        "schemaVersion": 4,
        "objective": "Transform a typed value",
        "criteria": ["The final result is ready."],
        "validator": {
            "source": "return await validateWorkflow();",
            "criteria": ["The final result is ready."]
        },
        "maxConcurrency": 1,
        "input": {"request": "summarize"},
        "inputSchema": {
            "type": "object",
            "properties": {"request": {"type": "string"}},
            "required": ["request"],
            "additionalProperties": false
        },
        "nodes": [
            {
                "id": "source",
                "capability": "script",
                "script": {"source": "return {value: input.request};"},
                "validator": {
                    "source": "return await validateSource();",
                    "criteria": ["The source output is a typed object."]
                },
                "instructions": "Read the request and produce a typed source value.",
                "dependsOn": [],
                "inputs": [],
                "outputs": [],
                "inputSchema": {
                    "type": "object",
                    "properties": {"request": {"type": "string"}},
                    "required": ["request"],
                    "additionalProperties": false
                },
                "outputSchema": {
                    "type": "object",
                    "properties": {"value": {"type": "string"}},
                    "required": ["value"],
                    "additionalProperties": false
                },
                "arguments": {},
                "timeoutSeconds": 60,
                "maxAttempts": 1
            },
            {
                "id": "consume",
                "capability": "script",
                "script": {"source": "return {result: input.value};"},
                "validator": {
                    "source": "return await validateConsumer();",
                    "criteria": ["The consumer retained the value."]
                },
                "instructions": "Use the source value to produce the final typed result.",
                "dependsOn": ["source"],
                "inputs": [],
                "outputs": [],
                "inputSchema": {
                    "type": "object",
                    "properties": {"value": {"type": "string"}},
                    "required": ["value"],
                    "additionalProperties": false
                },
                "outputSchema": {
                    "type": "object",
                    "properties": {"result": {"type": "string"}},
                    "required": ["result"],
                    "additionalProperties": false
                },
                "arguments": {},
                "timeoutSeconds": 60,
                "maxAttempts": 1
            }
        ],
        "edges": [
            {
                "from": "__input",
                "to": "source",
                "mappings": [{"fromPointer": "/request", "toPointer": "/request"}]
            },
            {
                "from": "source",
                "to": "consume",
                "mappings": [{"fromPointer": "/value", "toPointer": "/value"}]
            }
        ]
    })
}

#[test]
fn v4_scripts_require_bounded_sources_and_both_validator_levels() {
    let value = script_graph();
    let graph = parse(&value);
    assert!(validate_workflow_graph(&graph).is_ok());

    let serialized = serde_json::to_value(graph).unwrap();
    assert_eq!(
        serialized["validator"]["criteria"],
        json!(["The final result is ready."])
    );
    assert_eq!(
        serialized["nodes"][0]["script"]["source"],
        "return {value: input.request};"
    );

    let mut missing_workflow_validator = value.clone();
    missing_workflow_validator
        .as_object_mut()
        .unwrap()
        .remove("validator");
    assert!(codes(&missing_workflow_validator).contains(&"workflow_validator_required"));

    let mut mismatched_workflow_criteria = value.clone();
    mismatched_workflow_criteria["validator"]["criteria"] = json!(["Different criterion"]);
    assert!(codes(&mismatched_workflow_criteria).contains(&"workflow_validator_criteria_mismatch"));

    let mut missing_node_validator = value.clone();
    missing_node_validator["nodes"][0]
        .as_object_mut()
        .unwrap()
        .remove("validator");
    assert!(codes(&missing_node_validator).contains(&"node_validator_required"));

    let mut empty_node_validator_criteria = value.clone();
    empty_node_validator_criteria["nodes"][0]["validator"]["criteria"] = json!([]);
    assert!(codes(&empty_node_validator_criteria).contains(&"validator_criteria_required"));

    let mut oversized_script = value;
    oversized_script["nodes"][0]["script"]["source"] = json!("x".repeat(65_537));
    let graph: WorkflowGraph = serde_json::from_value(oversized_script).unwrap();
    assert!(
        validate_workflow_graph(&graph)
            .unwrap_err()
            .iter()
            .any(|diagnostic| diagnostic.code == "script_source_invalid")
    );
}

#[test]
fn v4_typed_scripts_validate_object_dataflow_and_forbid_retired_node_fields() {
    let graph = parse(&script_graph());
    let successes = HashMap::from([("source".to_owned(), r#"{"value":"typed"}"#.to_owned())]);
    assert_eq!(
        super::build_workflow_node_inputs(&graph, &graph.nodes[1], &successes).unwrap(),
        json!({"value":"typed"})
    );
    assert_eq!(
        super::validate_workflow_node_output(&graph.nodes[0], r#"{"value":"typed"}"#).unwrap(),
        json!({"value":"typed"})
    );
    assert!(super::validate_workflow_node_output(&graph.nodes[0], r#"["typed"]"#).is_err());

    let mut non_object_schema = script_graph();
    non_object_schema["nodes"][0]["inputSchema"] = json!({"type":"string"});
    assert!(codes(&non_object_schema).contains(&"node_schema_must_be_object"));

    let mut explicit_null_agent = script_graph();
    explicit_null_agent["nodes"][0]["agentId"] = Value::Null;
    assert!(codes(&explicit_null_agent).contains(&"node_field_incompatible"));

    let mut explicit_null_function = script_graph();
    explicit_null_function["nodes"][0]["function"] = Value::Null;
    assert!(codes(&explicit_null_function).contains(&"node_field_incompatible"));

    let schema = super::workflow_graph_schema();
    assert!(schema.get("oneOf").is_none());
    assert_eq!(schema["properties"]["schemaVersion"]["const"], 4);
    assert_eq!(
        schema["properties"]["nodes"]["items"]["properties"]["capability"]["const"],
        "script"
    );
}

#[test]
fn workflow_skill_graph_example_is_admissible() {
    let skill = include_str!("../skills/workflow-orchestration/references/graph.md");
    let examples: Vec<&str> = skill
        .split("```json\n")
        .skip(1)
        .map(|block| block.split("\n```").next().unwrap())
        .collect();
    assert!(!examples.is_empty());
    for example in examples {
        let graph = parse_workflow_graph(example.as_bytes()).unwrap();
        assert_eq!(graph.schema_version, 4);
        assert!(validate_workflow_graph(&graph).is_ok());
    }
}

#[test]
fn typed_nodes_may_omit_their_always_empty_legacy_io_lists() {
    for mut graph in [fork_join(), script_graph()] {
        for node in graph["nodes"].as_array_mut().unwrap() {
            let node = node.as_object_mut().unwrap();
            node.remove("inputs");
            node.remove("outputs");
        }

        let parsed = parse(&graph);

        assert!(
            parsed
                .nodes
                .iter()
                .all(|node| node.inputs.is_empty() && node.outputs.is_empty())
        );
        let reserialized = serde_json::to_value(&parsed).unwrap();
        assert_eq!(reserialized["nodes"][0]["inputs"], json!([]));
    }
}
