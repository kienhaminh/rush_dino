use serde_json::json;

use super::*;

#[test]
fn null_checks_and_candidates_leave_them_empty() {
    let arguments = json!({"projectId": "p", "conversationId": "c", "objective": "o",
        "mode": "reasoning", "checks": null, "candidates": null, "limits": null, "grant": null});
    if let Err(error) = super::super::parse_arguments::<InitialTask>(arguments) {
        panic!("null checks or candidates refused: {}", error.message);
    }
}
