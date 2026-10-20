//! Schema 4 script Workflow fixtures (a two-part note, slot blockers), the
//! script runtime they need, and the chat message text helper.
use serde_json::{json, Value};

pub fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// Lets Workflow scripts run: the process backend with the signed Supervisor
/// helper built next to the integration test binary.
pub fn enable_scripts(config: &mut rushdino_common::AppConfig) {
    let supervisor = std::env::current_exe()
        .expect("integration test executable")
        .parent()
        .and_then(std::path::Path::parent)
        .expect("Cargo test target directory")
        .join("rushdino-supervisor");
    assert!(
        supervisor.is_file(),
        "build and sign the rushdino-supervisor helper before this test: {}",
        supervisor.display()
    );
    config.commands.process.enabled = true;
    config.commands.process.supervisor_path = Some(supervisor);
}

/// A schema 4 script node returning `{"text": text}`; its validator passes
/// only that output and quotes it.
pub fn script_node(id: &str, depends_on: &[&str], text: &str, timeout_seconds: u64) -> Value {
    let quoted = serde_json::to_string(text).expect("text literal");
    json!({
        "id": id,
        "capability": "script",
        "instructions": format!("Return {text}"),
        "dependsOn": depends_on,
        "inputs": [],
        "outputs": [],
        "timeoutSeconds": timeout_seconds,
        "maxAttempts": 1,
        "script": {"source": format!("return {{text: {quoted}}};")},
        "validator": {
            "source": format!("const passed = input.value.text === {quoted}; return {{passed, summary: passed ? 'Output verified.' : 'Output differs.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: '{id}', quote: {quoted}}}]}}))}};"),
            "criteria": [format!("{id} returns its text")]
        },
        "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": false},
        "outputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"], "additionalProperties": false}
    })
}

/// A schema 4 graph over `nodes` (from [`script_node`]) whose validator passes
/// every criterion when every node produced output, quoting each output.
pub fn script_graph(objective: &str, criteria: &[&str], nodes: Vec<Value>) -> Value {
    let ids: Vec<Value> = nodes.iter().map(|node| node["id"].clone()).collect();
    let edges: Vec<Value> = nodes
        .iter()
        .flat_map(|node| {
            let to = node["id"].clone();
            node["dependsOn"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |from| json!({"from": from, "to": to, "mappings": []}))
        })
        .collect();
    let ids = Value::Array(ids);
    json!({
        "schemaVersion": 4,
        "objective": objective,
        "criteria": criteria,
        "maxConcurrency": 1,
        "nodes": nodes,
        "edges": edges,
        "validator": {
            "source": format!("const ids = {ids}; const outputs = input.inputs.outputs; const passed = ids.every(id => typeof outputs[id] === 'string' && outputs[id].length > 0); return {{passed, summary: passed ? 'Every node produced output.' : 'A node output is missing.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: ids.filter(id => outputs[id]).map(id => ({{nodeId: id, quote: outputs[id]}}))}}))}};"),
            "criteria": criteria
        }
    })
}

/// Mirrors `MAX_CONCURRENT_ATTEMPTS` in `src/orchestration/workflow_dispatch.rs`.
pub const DISPATCH_SLOTS: usize = 4;

/// One Workflow whose [`DISPATCH_SLOTS`] parallel scripts loop until stopped,
/// so Workflows started after it execute with no attempt in flight.
pub fn slot_blocker_graph() -> Value {
    let nodes = (0..DISPATCH_SLOTS)
        .map(|slot| {
            let mut node = script_node(&format!("loop-{slot}"), &[], "never returned", 60);
            node["script"]["source"] = json!("for (;;) {}");
            node
        })
        .collect();
    let mut graph = script_graph("Hold every dispatcher slot", &["Every loop returns"], nodes);
    graph["maxConcurrency"] = json!(DISPATCH_SLOTS);
    graph
}

/// Part A, then part B, as schema 4 scripts.
pub fn workflow_graph() -> Value {
    script_graph(
        "Write a two-part note",
        &["Part A is written", "Part B is written"],
        vec![
            script_node("a", &[], "Part A: the opening.", 60),
            script_node("b", &["a"], "Part B: the closing.", 60),
        ],
    )
}
