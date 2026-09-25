use super::parse_reconcile;
use crate::orchestration::command_digest;
use serde_json::json;

#[test]
fn reconciliation_cannot_assert_an_outcome_and_replay_binds_original_version() {
    let body = json!({
        "schemaVersion": 1, "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "reconcile", "expectedWorkVersion": 3, "expectedRevisionId": null,
        "payload": {}
    });
    let parsed = parse_reconcile(&serde_json::to_vec(&body).unwrap()).unwrap();
    let original = command_digest("reconcile:work", &parsed).unwrap();
    let mut changed = body.clone();
    changed["payload"] = json!({"effectsKnown": true});
    assert!(parse_reconcile(&serde_json::to_vec(&changed).unwrap()).is_err());
    let mut changed = body.clone();
    changed["expectedWorkVersion"] = json!(4);
    let parsed = parse_reconcile(&serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_ne!(original, command_digest("reconcile:work", &parsed).unwrap());
    let raw = serde_json::to_string(&body).unwrap();
    let duplicate = raw.replacen('{', "{\"operation\":\"cancel\",", 1);
    assert!(parse_reconcile(duplicate.as_bytes()).is_err());
}
