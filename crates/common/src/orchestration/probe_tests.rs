use super::*;
use serde_json::{json, Value};

const COMMAND_ID: &str = "00000000-0000-4000-8000-000000000001";
const FINGERPRINT: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn probe_envelope() -> Value {
    json!({
        "schemaVersion": 1,
        "commandId": COMMAND_ID,
        "expectedWorkVersion": 0,
        "contextFingerprint": FINGERPRINT,
        "task": "code",
        "class": "tool"
    })
}

fn reply_envelope() -> Value {
    json!({
        "protocolVersion": 1,
        "outcome": "supported",
        "effectiveModel": "fixture-model",
        "actualTokens": 17,
        "actualCostUsd": 0.0,
        "capabilities": ["code_write", "test"]
    })
}

#[test]
fn probe_envelope_is_strict_bounded_and_defaults_setup_identity() {
    let command = parse_probe(&serde_json::to_vec(&probe_envelope()).unwrap()).unwrap();
    assert_eq!(command.work_id, None);
    assert_eq!(command.expected_revision_id, None);
    assert_eq!(command.requested_model, None);
    assert_eq!(command.task.as_str(), "code");
    assert_eq!(command.class.as_str(), "tool");

    let mut work_probe = probe_envelope();
    work_probe["workId"] = json!("work_00000000-0000-4000-8000-000000000002");
    work_probe["expectedWorkVersion"] = json!(9);
    work_probe["expectedRevisionId"] = json!("rev_0001");
    work_probe["requestedModel"] = json!("fixture/vendor-model-1");
    let parsed = parse_probe(&serde_json::to_vec(&work_probe).unwrap()).unwrap();
    assert_eq!(parsed.expected_work_version, 9);
    assert_eq!(
        parsed.requested_model.as_deref(),
        Some("fixture/vendor-model-1")
    );

    // Schema-version policy is checked by the command owner after replay lookup.
    work_probe["schemaVersion"] = json!(2);
    assert_eq!(
        parse_probe(&serde_json::to_vec(&work_probe).unwrap())
            .unwrap()
            .schema_version,
        2
    );

    let encoded = serde_json::to_string(&probe_envelope()).unwrap();
    let duplicate = encoded.replacen('{', "{\"class\":\"metadata\",", 1);
    assert!(parse_probe(duplicate.as_bytes()).is_err());
    let mut unknown = probe_envelope();
    unknown["executable"] = json!("/raw/path");
    assert!(parse_probe(&serde_json::to_vec(&unknown).unwrap()).is_err());
    let mut invalid = probe_envelope();
    invalid["contextFingerprint"] = json!("not-a-fingerprint");
    assert!(parse_probe(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = probe_envelope();
    invalid["requestedModel"] = json!("/private/model");
    assert!(parse_probe(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = probe_envelope();
    invalid["commandId"] = json!("not-a-uuid");
    assert!(parse_probe(&serde_json::to_vec(&invalid).unwrap()).is_err());
    assert!(parse_probe(&vec![b'x'; 65_537]).is_err());
}

#[test]
fn resume_uses_command_endpoint_payload_and_defaults_task_to_planner() {
    let envelope = json!({
        "schemaVersion": 1,
        "commandId": COMMAND_ID,
        "operation": "resume",
        "expectedWorkVersion": 3,
        "expectedRevisionId": null,
        "payload": {}
    });
    let command = parse_resume(&serde_json::to_vec(&envelope).unwrap()).unwrap();
    assert_eq!(command.operation, ResumeOperation::Resume);
    assert_eq!(command.payload.task, ProbeTask::Planner);
    assert_eq!(command.payload.preferred_connection_id, None);

    let mut with_payload = envelope.clone();
    with_payload["payload"] = json!({
        "preferredConnectionId": "fake_fixture",
        "task": "review"
    });
    let command = parse_resume(&serde_json::to_vec(&with_payload).unwrap()).unwrap();
    assert_eq!(
        command.payload.preferred_connection_id.as_deref(),
        Some("fake_fixture")
    );
    assert_eq!(command.payload.task, ProbeTask::Review);

    let mut invalid = envelope;
    invalid["workId"] = json!("path/like");
    assert!(parse_resume(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = with_payload.clone();
    invalid["payload"]["unexpected"] = json!(true);
    assert!(parse_resume(&serde_json::to_vec(&invalid).unwrap()).is_err());
    let encoded = serde_json::to_string(&with_payload).unwrap();
    let duplicate = encoded.replacen('{', "{\"commandId\":\"second\",", 1);
    assert!(parse_resume(duplicate.as_bytes()).is_err());
}

#[test]
fn operation_digest_is_typed_domain_separated_and_materializes_defaults() {
    let first = parse_probe(&serde_json::to_vec(&probe_envelope()).unwrap()).unwrap();
    let mut explicit_defaults = probe_envelope();
    explicit_defaults["workId"] = Value::Null;
    explicit_defaults["expectedRevisionId"] = Value::Null;
    explicit_defaults["requestedModel"] = Value::Null;
    let reversed = format!(
        "{{{}}}",
        explicit_defaults
            .as_object()
            .unwrap()
            .iter()
            .rev()
            .map(|(key, value)| format!("{}:{value}", serde_json::to_string(key).unwrap()))
            .collect::<Vec<_>>()
            .join(",")
    );
    let second = parse_probe(reversed.as_bytes()).unwrap();
    assert_eq!(
        command_digest("probe", &first).unwrap(),
        command_digest("probe", &second).unwrap()
    );
    assert_ne!(
        command_digest("probe", &first).unwrap(),
        command_digest("resume", &first).unwrap()
    );
    let mut changed = first.clone();
    changed.expected_work_version += 1;
    assert_ne!(
        command_digest("probe", &first).unwrap(),
        command_digest("probe", &changed).unwrap()
    );
}

#[test]
fn fixture_probe_reply_accepts_only_supported_wire_values_and_safe_usage() {
    let reply = parse_probe_reply(&serde_json::to_vec(&reply_envelope()).unwrap()).unwrap();
    assert_eq!(reply.protocol_version, 1);
    assert_eq!(reply.outcome, ProbeOutcome::Supported);
    assert_eq!(reply.effective_model, Some(FixtureModel::Fixture));
    assert_eq!(
        reply.capabilities,
        vec![ProbeCapability::CodeWrite, ProbeCapability::Test]
    );

    let omitted_defaults = json!({ "protocolVersion": 1, "outcome": "unknown" });
    let parsed = parse_probe_reply(&serde_json::to_vec(&omitted_defaults).unwrap()).unwrap();
    assert_eq!(parsed.capabilities, Vec::<ProbeCapability>::new());
    assert_eq!(parsed.actual_tokens, None);

    let encoded = serde_json::to_string(&reply_envelope()).unwrap();
    let duplicate = encoded.replacen('{', "{\"outcome\":\"blocked\",", 1);
    assert!(parse_probe_reply(duplicate.as_bytes()).is_err());

    let mut invalid = reply_envelope();
    invalid["protocolVersion"] = json!(2);
    assert!(parse_probe_reply(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = reply_envelope();
    invalid["actualTokens"] = json!(i64::MAX as u64 + 1);
    assert!(parse_probe_reply(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = reply_envelope();
    invalid["actualCostUsd"] = json!(-0.01);
    assert!(parse_probe_reply(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = reply_envelope();
    invalid["effectiveModel"] = json!("codex-live-model");
    assert!(parse_probe_reply(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = reply_envelope();
    invalid["filesystemPath"] = json!("/private/path");
    let error = parse_probe_reply(&serde_json::to_vec(&invalid).unwrap()).unwrap_err();
    assert!(!error.contains("private"));
    assert!(parse_probe_reply(&vec![b'x'; 65_537]).is_err());
}
