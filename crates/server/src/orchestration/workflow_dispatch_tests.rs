use serde_json::json;

use super::script_outcome;

#[test]
fn a_script_that_never_ran_names_the_command_error() {
    let error = script_outcome(&json!({
        "status": "failed",
        "error": {
            "code": "sandbox_unavailable",
            "message": "the confined process backend is unavailable",
            "details": {"reason": "the Supervisor helper changed since it was verified"}
        }
    }))
    .unwrap_err()
    .to_string();
    assert!(
        error.contains(
            "sandbox_unavailable: the confined process backend is unavailable \
             (the Supervisor helper changed since it was verified)"
        ),
        "{error}"
    );
}

#[test]
fn a_failed_child_keeps_its_reason() {
    let error = script_outcome(&json!({
        "status": "failed",
        "error": "script or a required child did not succeed: a.txt not fully read"
    }))
    .unwrap_err()
    .to_string();
    assert!(error.contains("failed: a.txt not fully read"), "{error}");
}
