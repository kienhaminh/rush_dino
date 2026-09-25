use super::{parse_coder_reply, CoderOutcomeKind};

#[test]
fn parses_candidate_reply_without_claiming_more_than_fixture_observation() {
    let reply = parse_coder_reply(
        br#"{"protocolVersion":1,"effectiveModel":"fixture-model","actualTokens":23,"actualCostUsd":0.02,"outcome":"candidate","scopeObserved":true}"#,
    )
    .expect("valid coder reply");

    assert_eq!(reply.outcome, CoderOutcomeKind::Candidate);
    assert!(reply.scope_observed);
    assert_eq!(reply.actual_tokens, Some(23));
}

#[test]
fn rejects_forged_fields_and_malformed_values_without_echoing_them() {
    for input in [
        br#"{"protocolVersion":1,"outcome":"candidate","scopeObserved":true,"argv":["SENTINEL_SECRET"]}"#.as_slice(),
        br#"{"protocolVersion":1,"effectiveModel":"SENTINEL_SECRET","outcome":"candidate","scopeObserved":true}"#.as_slice(),
    ] {
        let error = parse_coder_reply(input).expect_err("untrusted reply must be rejected");
        assert_eq!(error, "invalid_coder_reply");
        assert!(!error.contains("SENTINEL_SECRET"));
    }
}

#[test]
fn rejects_unpersistable_usage_values() {
    let too_many_tokens = format!(
        r#"{{"protocolVersion":1,"actualTokens":{},"outcome":"candidate","scopeObserved":true}}"#,
        u64::MAX
    );
    let unrepresentable_cost = format!(
        r#"{{"protocolVersion":1,"actualCostUsd":{},"outcome":"candidate","scopeObserved":true}}"#,
        (i64::MAX as f64 / 1_000_000.0) * 2.0
    );

    assert_eq!(
        parse_coder_reply(too_many_tokens.as_bytes()),
        Err("invalid_coder_reply")
    );
    assert_eq!(
        parse_coder_reply(unrepresentable_cost.as_bytes()),
        Err("invalid_coder_reply")
    );
}

#[test]
fn rejects_unknown_protocol_versions_and_oversized_replies() {
    let wrong_version = br#"{"protocolVersion":2,"outcome":"blocked","scopeObserved":false}"#;
    assert_eq!(parse_coder_reply(wrong_version), Err("invalid_coder_reply"));
    assert_eq!(
        parse_coder_reply(&vec![b' '; 65_537]),
        Err("coder_reply_too_large")
    );
}
