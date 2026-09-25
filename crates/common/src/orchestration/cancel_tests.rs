use super::*;

fn envelope() -> serde_json::Value {
    serde_json::json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "cancel",
    })
}

#[test]
fn cancel_envelope_parses_without_expected_version() {
    let bytes = serde_json::to_vec(&envelope()).unwrap();
    assert_eq!(command_operation(&bytes).as_deref(), Some("cancel"));
    let command = parse_cancel(&bytes).unwrap();
    assert_eq!(command.operation, CancelOperation::Cancel);
    assert_eq!(command.payload, CancelPayload::default());
}

#[test]
fn cancel_envelope_rejects_unknown_fields_and_bad_ids() {
    let mut value = envelope();
    value["expectedWorkVersion"] = serde_json::json!(3);
    assert!(parse_cancel(&serde_json::to_vec(&value).unwrap()).is_err());
    let mut value = envelope();
    value["payload"] = serde_json::json!({"force": true});
    assert!(parse_cancel(&serde_json::to_vec(&value).unwrap()).is_err());
    let mut value = envelope();
    value["commandId"] = serde_json::json!("not-a-uuid");
    assert!(parse_cancel(&serde_json::to_vec(&value).unwrap()).is_err());
    let mut value = envelope();
    value["operation"] = serde_json::json!("resume");
    assert!(parse_cancel(&serde_json::to_vec(&value).unwrap()).is_err());
    assert_eq!(command_operation(b"{}"), None);
}
