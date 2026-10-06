//! A two-node Workflow (part A, then part B) and the mock verifier's reply for it.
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

pub fn workflow_graph() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Write a two-part note",
        "criteria": ["Part A is written", "Part B is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "a", "capability": "agent", "instructions": "Write part A.", "dependsOn": [], "inputs": [], "outputs": ["part-a"], "timeoutSeconds": 60, "maxAttempts": 1},
            {"id": "b", "capability": "agent", "instructions": "Write part B.", "dependsOn": ["a"], "inputs": ["part-a"], "outputs": ["part-b"], "timeoutSeconds": 60, "maxAttempts": 1}
        ]
    })
}

pub fn verification(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("node request JSON");
    let outputs = request["inputs"]["outputs"].as_object().expect("outputs");
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| {
            let node = if criterion.as_str().unwrap_or_default().contains("Part A") {
                "a"
            } else {
                "b"
            };
            json!({
                "criterion": criterion,
                "passed": true,
                "evidence": [{"nodeId": node, "quote": outputs[node]}],
            })
        })
        .collect();
    json!({"passed": true, "criteria": criteria, "summary": "Both parts are written."}).to_string()
}
