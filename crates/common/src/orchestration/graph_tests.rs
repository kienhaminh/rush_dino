use std::collections::{HashMap, HashSet};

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

#[test]
fn v3_legacy_io_diagnostic_explains_the_typed_dataflow_repair() {
    let mut legacy_io = typed_graph();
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
    let mut unsupported_schema = typed_graph();
    unsupported_schema["nodes"][0]["inputSchema"]["pattern"] = json!("^value");

    let diagnostics = parse_workflow_graph(unsupported_schema.to_string().as_bytes()).unwrap_err();

    assert!(diagnostics.iter().any(|diagnostic| diagnostic.to_string()
        == "schema_keyword_unsupported at graph.nodes[0].inputSchema.pattern"));
}

#[test]
fn workflow_skill_tool_work_example_is_an_admissible_agent_session_graph() {
    let skill = crate::skills::WORKFLOW_ORCHESTRATION_SKILL;
    let section = skill
        .split_once("## Graph shape: tool work by teammates")
        .expect("tool work section")
        .1;
    let example = section
        .split_once("```json\n")
        .and_then(|(_, rest)| rest.split_once("\n```"))
        .expect("json example")
        .0;

    let graph = parse_workflow_graph(example.as_bytes()).unwrap();

    assert_eq!(graph.schema_version, 3);
    assert!(graph.nodes.iter().all(|node| {
        node.capability == super::WorkflowGraphCapability::AgentSession && node.agent_id.is_some()
    }));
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
    assert!(validate_workflow_graph(&graph)
        .unwrap_err()
        .iter()
        .any(|diagnostic| diagnostic.code == "script_source_invalid"));
}

#[test]
fn v4_typed_scripts_validate_object_dataflow_and_old_schemas_forbid_new_fields() {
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

    let mut v2_with_explicit_null = fork_join();
    v2_with_explicit_null["validator"] = Value::Null;
    assert!(codes(&v2_with_explicit_null).contains(&"graph_feature_requires_v4"));

    let mut v3_with_node_field = typed_graph();
    v3_with_node_field["nodes"][0]["script"] = Value::Null;
    assert!(codes(&v3_with_node_field).contains(&"graph_feature_requires_v4"));

    let schema = super::workflow_graph_schema();
    assert_eq!(schema["oneOf"].as_array().unwrap().len(), 3);
    assert_eq!(
        schema["oneOf"][2]["properties"]["schemaVersion"]["const"],
        4
    );
}

#[test]
fn graph_schema_states_which_capabilities_run_tools() {
    let schema = super::workflow_graph_schema();
    let description = |value: &Value| value["description"].as_str().unwrap_or_default().to_owned();

    let v2 = &schema["oneOf"][0]["properties"];
    assert!(description(&v2["schemaVersion"]).contains("schemaVersion 3"));
    assert!(
        description(&v2["nodes"]["items"]["properties"]["capability"]).contains("without tools")
    );

    let session = schema["oneOf"][1]["properties"]["nodes"]["items"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|branch| branch["properties"]["capability"]["const"] == "agent_session")
        .unwrap();
    assert!(description(&session["properties"]["capability"]).contains("agentId"));
}

#[test]
fn typed_nodes_may_omit_their_always_empty_legacy_io_lists() {
    for mut graph in [typed_graph(), script_graph()] {
        for node in graph["nodes"].as_array_mut().unwrap() {
            let node = node.as_object_mut().unwrap();
            node.remove("inputs");
            node.remove("outputs");
        }

        let parsed = parse(&graph);

        assert!(parsed
            .nodes
            .iter()
            .all(|node| node.inputs.is_empty() && node.outputs.is_empty()));
        let reserialized = serde_json::to_value(&parsed).unwrap();
        assert_eq!(reserialized["nodes"][0]["inputs"], json!([]));
    }
}
