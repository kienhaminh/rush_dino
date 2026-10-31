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

#[test]
fn an_unknown_argument_names_what_the_action_accepts() {
    let error = validate_arguments(&json!({"action": "list", "projectId": "project-1"}))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unknown workflow argument: projectId"),
        "{error}"
    );
    assert!(error.contains("list accepts action, limit"), "{error}");
}

#[test]
fn retired_template_actions_say_so_before_checking_fields() {
    for action in ["template_save", "template_run"] {
        let error = validate_arguments(&json!({"action": action}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("which are retired"), "{error}");
    }
}
