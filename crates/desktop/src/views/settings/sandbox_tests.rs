use serde_json::json;

use super::sandbox::*;

#[test]
fn a_repository_shows_by_its_folder_name() {
    assert_eq!(repo_name("/Users/kim/code/app"), "app");
    assert_eq!(repo_name("/Users/kim/code/app/"), "app");
    assert_eq!(repo_name("C:\\code\\app"), "app");
    assert_eq!(repo_name("app"), "app");
}

#[test]
fn times_read_as_how_long_ago() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-11T10:00:00Z")
        .unwrap()
        .timestamp();
    assert_eq!(ago("2026-12-11T09:59:30Z", now), "just now");
    assert_eq!(ago("2026-12-11T09:55:00.123Z", now), "5 min ago");
    assert_eq!(ago("2026-12-11T07:00:00Z", now), "3 h ago");
    assert_eq!(ago("2026-12-10T09:00:00Z", now), "yesterday");
    assert_eq!(ago("2026-12-06T10:00:00Z", now), "5 days ago");
    assert_eq!(ago("not a time", now), "not a time");
}

#[test]
fn a_grant_says_who_has_it_and_why() {
    let grant = |by: &str| GrantEntry {
        bot_id: "scout".into(),
        kind: "host".into(),
        value: "api.example.com".into(),
        granted_by: by.into(),
        reason: "weather report".into(),
    };
    assert_eq!(
        grant_detail(&grant("reviewer")),
        "scout · host · allowed by the reviewer · weather report"
    );
    assert_eq!(
        grant_detail(&grant("operator")),
        "scout · host · allowed by you · weather report"
    );
    assert_eq!(
        grant_detail(&grant("learned")),
        "scout · host · reached before the sandbox blocked"
    );
    let always = GrantEntry {
        bot_id: "writer".into(),
        kind: "connector".into(),
        value: "gmail__create_draft".into(),
        granted_by: "operator".into(),
        reason: String::new(),
    };
    assert_eq!(
        grant_detail(&always),
        "writer · connector action · allowed by you"
    );
}

#[test]
fn an_undo_reports_what_it_put_back() {
    assert_eq!(
        undo_summary(&json!({ "restored": ["a", "b"], "removed": ["c"] })),
        "Put back 2 files and removed 1 file the run added."
    );
    assert_eq!(
        undo_summary(&json!({ "restored": ["a"], "removed": [], "headNow": "abc" })),
        "Put back 1 file. The run's commits stay."
    );
    assert_eq!(
        undo_summary(&json!({ "restored": [], "removed": [] })),
        "Nothing had changed since the snapshot."
    );
}

#[test]
fn lists_parse_from_the_server_and_say_when_they_cannot() {
    let checkpoints = parse_checkpoints(&json!({ "items": [
        { "id": "c1", "runId": "r", "botId": "scout", "repo": "/r", "commitId": "x",
          "createdAt": "2026-12-11T10:00:00Z", "restoredAt": null, "untrackedLeftOut": false }
    ]}))
    .unwrap();
    assert_eq!(checkpoints[0].bot_id, "scout");
    assert!(parse_grants(&json!({ "nope": [] })).is_err());
}
