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
