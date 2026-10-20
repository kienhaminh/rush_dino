use serde_json::json;

use super::validate_arguments;

#[test]
fn create_requires_a_project() {
    let graph = json!({"schemaVersion": 4});
    for args in [
        json!({"action": "create", "graph": graph}),
        json!({"action": "create", "graph": graph, "projectId": " "}),
    ] {
        let error = validate_arguments(&args).unwrap_err().to_string();
        assert!(error.contains("projectId"), "{error}");
    }
    validate_arguments(&json!({"action": "create", "graph": graph, "projectId": "project-1"}))
        .unwrap();
}
