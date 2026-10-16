use rushdino_common::provider_failure::{ProviderErrorKind, ProviderFailure};

use super::*;

#[test]
fn provider_rejection_names_class_and_status_without_upstream_body() {
    let error = AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(400),
        message: "HTTP 400: {\"error\":\"credit balance is too low\"}".into(),
    });
    let message = attention_message(&error);
    assert!(
        message.contains("rejected the request (HTTP 400)"),
        "{message}"
    );
    assert!(!message.contains("credit"), "{message}");
}

#[test]
fn malformed_and_invalid_decisions_are_repairable_but_completions_are_not() {
    assert!(decision_format_problem("{\"decision\":\"continue\"")
        .is_some_and(|problem| problem.contains("not a valid decision object")));
    let invalid = json!({"decision":"continue","processId":"analysis","graph":{
        "schemaVersion":3,"objective":"o","criteria":["c"],"maxConcurrency":1,
        "nodes":[{"id":"n","capability":"agent","instructions":"i","dependsOn":[],"inputs":[],"outputs":[],
            "timeoutSeconds":60,"maxAttempts":1,
            "inputSchema":{"type":"object","properties":{},"additionalProperties":false,"arguments":{}},
            "outputSchema":{"type":"object","properties":{},"additionalProperties":false},"arguments":{}}]}});
    assert!(
        decision_format_problem(&invalid.to_string()).is_some_and(|problem| problem
            .contains("schema_keyword_unsupported at graph.nodes[0].inputSchema.arguments"))
    );
    let complete = json!({"decision":"complete","summary":"s","criteriaEvidence":[]});
    assert_eq!(decision_format_problem(&complete.to_string()), None);
}
