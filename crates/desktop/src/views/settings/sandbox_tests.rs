use serde_json::json;

use super::sandbox::*;

#[test]
fn sandbox_parsers_decode_checkpoints_grants_and_pending_items() {
    let checkpoints = parse_checkpoints(&json!({ "items": [
        { "id": "c1", "runId": "r", "botId": "scout", "repo": "/r", "commitId": "x",
          "createdAt": "2026-12-11T10:00:00Z", "restoredAt": null, "untrackedLeftOut": false }
    ]}))
    .unwrap();
    assert_eq!(checkpoints[0].bot_id, "scout");
    assert!(parse_grants(&json!({ "nope": [] })).is_err());

    let pending = parse_pending(&json!({ "items": [
        {
            "id": "pend-1", "botId": "coder", "conversationId": "conv-9",
            "kind": "path", "value": "/Users/kim/Desktop", "reason": "Write summary export",
            "createdAt": "2027-01-02T10:00:00Z", "expiresAt": "2027-01-02T10:15:00Z"
        },
        {
            "id": "pend-2", "botId": "scout",
            "kind": "host", "value": "api.stripe.com",
            "createdAt": "2027-01-02T10:01:00Z", "expiresAt": "2027-01-02T10:16:00Z"
        }
    ]}))
    .unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(
        (
            pending[0].id.as_str(),
            pending[0].bot_id.as_str(),
            pending[0].conversation_id.as_str(),
            pending[0].kind.as_str(),
            pending[0].value.as_str(),
            pending[0].reason.as_str(),
        ),
        (
            "pend-1",
            "coder",
            "conv-9",
            "path",
            "/Users/kim/Desktop",
            "Write summary export",
        )
    );
    assert_eq!(
        (
            pending[1].conversation_id.as_str(),
            pending[1].reason.as_str()
        ),
        ("", "")
    );
    assert!(parse_pending(&json!({ "wrong": [] })).is_err());
}

#[test]
fn sandbox_grant_undo_repo_and_relative_time_formatting() {
    for path in [
        "/Users/kim/code/app",
        "/Users/kim/code/app/",
        "C:\\code\\app",
        "app",
    ] {
        assert_eq!(repo_name(path), "app", "{path}");
    }

    let now = chrono::DateTime::parse_from_rfc3339("2026-12-11T10:00:00Z")
        .unwrap()
        .timestamp();
    for (ts, expected) in [
        ("2026-12-11T09:59:30Z", "just now"),
        ("2026-12-11T09:55:00.123Z", "5 min ago"),
        ("2026-12-11T07:00:00Z", "3 h ago"),
        ("2026-12-10T09:00:00Z", "yesterday"),
        ("2026-12-06T10:00:00Z", "5 days ago"),
        ("not a time", "not a time"),
    ] {
        assert_eq!(
            crate::models::format::ago_verbose(ts, now),
            expected,
            "{ts}"
        );
    }

    let grant = |by: &str| GrantEntry {
        bot_id: "scout".into(),
        kind: "host".into(),
        value: "api.example.com".into(),
        granted_by: by.into(),
        reason: "weather report".into(),
    };
    assert_eq!(
        grant_detail(&grant("reviewer")),
        "scout, host, allowed by the reviewer: weather report"
    );
    assert_eq!(
        grant_detail(&grant("operator")),
        "scout, host, allowed by you: weather report"
    );
    assert_eq!(
        grant_detail(&grant("learned")),
        "scout, host, reached before the sandbox blocked"
    );
    let path_grant = GrantEntry {
        bot_id: "coder".into(),
        kind: "path".into(),
        value: "/Users/kim/Desktop".into(),
        granted_by: "operator".into(),
        reason: "   ".into(),
    };
    assert_eq!(grant_detail(&path_grant), "coder, folder, allowed by you");

    for (payload, expected) in [
        (
            json!({ "restored": ["a", "b"], "removed": ["c"] }),
            "Put back 2 files and removed 1 file the run added.",
        ),
        (
            json!({ "restored": ["a"], "removed": [], "headNow": "abc" }),
            "Put back 1 file. The run's commits stay.",
        ),
        (
            json!({ "restored": [], "removed": ["only.txt"] }),
            "Removed 1 file the run added.",
        ),
        (
            json!({ "restored": [], "removed": [] }),
            "Nothing had changed since the snapshot.",
        ),
    ] {
        assert_eq!(undo_summary(&payload), expected);
    }
}

#[test]
fn pending_formatting_covers_detail_expiry_decision_and_feedback() {
    let path_pending = PendingEntry {
        id: "p1".into(),
        bot_id: "coder".into(),
        conversation_id: "conv-1".into(),
        kind: "path".into(),
        value: "/Users/kim/Desktop".into(),
        reason: "save release notes".into(),
        created_at: "2027-01-02T10:00:00Z".into(),
        expires_at: "2027-01-02T10:15:00Z".into(),
    };
    let host_pending = PendingEntry {
        id: "p2".into(),
        bot_id: "scout".into(),
        conversation_id: String::new(),
        kind: "host".into(),
        value: "api.example.com".into(),
        reason: "  ".into(),
        created_at: "2027-01-02T10:00:00Z".into(),
        expires_at: "2027-01-02T12:00:00Z".into(),
    };

    assert_eq!(
        pending_detail(&path_pending),
        "coder, folder: save release notes"
    );
    assert_eq!(pending_detail(&host_pending), "scout, host");

    assert_eq!(PendingDecision::Once.as_str(), "once");
    assert_eq!(PendingDecision::Always.as_str(), "always");
    assert_eq!(PendingDecision::Deny.as_str(), "deny");

    assert_eq!(
        pending_feedback(&path_pending, PendingDecision::Once),
        "Allowed coder to use /Users/kim/Desktop once."
    );
    assert_eq!(
        pending_feedback(&path_pending, PendingDecision::Always),
        "Allowed coder to use /Users/kim/Desktop beyond this turn."
    );
    assert_eq!(
        pending_feedback(&host_pending, PendingDecision::Deny),
        "Denied scout access to api.example.com."
    );

    let now = chrono::DateTime::parse_from_rfc3339("2027-01-02T10:00:00Z")
        .unwrap()
        .timestamp();
    for (expires, expected) in [
        ("2027-01-02T09:59:59Z", "expired"),
        ("2027-01-02T10:00:30Z", "< 1 min left"),
        ("2027-01-02T10:15:00Z", "15 min left"),
        ("2027-01-02T12:00:00Z", "2 h left"),
        ("not-a-time", ""),
    ] {
        assert_eq!(expires_in(expires, now), expected, "{expires}");
    }
}
