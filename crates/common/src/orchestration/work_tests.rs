use super::*;
use serde_json::json;
fn envelope() -> serde_json::Value {
    json!({"schemaVersion":1,"commandId":"00000000-0000-4000-8000-000000000001",
        "workId":"work_00000000-0000-4000-8000-000000000002","expectedWorkVersion":0,
        "request":"Fix test", "workspaceProfileId":"repo", "baseRef":"dev",
        "scopeProfileId":"local", "budgetProfileId":"small"})
}
#[test]
fn key_order_and_materialized_defaults_preserve_identity() {
    let first = parse_create_work(&serde_json::to_vec(&envelope()).unwrap()).unwrap();
    let mut value = envelope();
    value["objective"] = json!(null);
    value["criteria"] = json!([]);
    value["expectedRevisionId"] = json!(null);
    let reversed = format!(
        "{{{}}}",
        value
            .as_object()
            .unwrap()
            .iter()
            .rev()
            .map(|(k, v)| format!("{}:{}", serde_json::to_string(k).unwrap(), v))
            .collect::<Vec<_>>()
            .join(",")
    );
    let second = parse_create_work(reversed.as_bytes()).unwrap();
    assert_eq!(
        canonical_digest(&first).unwrap(),
        canonical_digest(&second).unwrap()
    );
    let mut changed = second.clone();
    changed.expected_work_version = 1;
    assert_ne!(
        canonical_digest(&first).unwrap(),
        canonical_digest(&changed).unwrap()
    );
    changed = second.clone();
    changed.schema_version = 2;
    assert_ne!(
        canonical_digest(&first).unwrap(),
        canonical_digest(&changed).unwrap()
    );
    changed = second;
    changed.criteria = vec!["a".into(), "b".into()];
    let before = canonical_digest(&changed).unwrap();
    changed.criteria.reverse();
    assert_ne!(before, canonical_digest(&changed).unwrap());
}
#[test]
fn duplicate_unknown_nonfinite_and_oversized_inputs_are_rejected() {
    let raw = serde_json::to_string(&envelope()).unwrap();
    let duplicate = raw.replacen('{', "{\"request\":\"duplicate\",", 1);
    assert!(parse_create_work(duplicate.as_bytes()).is_err());
    let mut value = envelope();
    value["actor"] = json!("operator");
    assert!(parse_create_work(&serde_json::to_vec(&value).unwrap()).is_err());
    assert!(parse_create_work(raw.replace(":0", ":NaN").as_bytes()).is_err());
    let mut value = envelope();
    value["request"] = json!("x".repeat(32769));
    assert!(parse_create_work(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn command_profile_ids_use_the_existing_config_identifier_contract() {
    let mut value = envelope();
    value["workspaceProfileId"] = json!("repo.v1");
    assert!(parse_create_work(&serde_json::to_vec(&value).unwrap()).is_ok());
}
