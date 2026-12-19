use serde_json::{json, Value};

use super::*;

pub(crate) const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// A pull request as GitHub's GraphQL API answers the `Status` fragment.
pub(crate) fn raw(number: u64, state: &str, rollup: Option<&str>, decision: Option<&str>) -> Value {
    json!({
        "id": format!("PR_{number}"), "number": number, "title": format!("Fix {number}"),
        "url": format!("https://github.com/acme/app/pull/{number}"),
        "state": state, "isDraft": false, "viewerDidAuthor": false,
        "updatedAt": "2026-12-18T00:00:00Z", "author": {"login": "octo"},
        "baseRefName": "main", "headRefName": "fix", "headRefOid": SHA,
        "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": decision,
        "lastCommit": {"nodes": [{"commit": {"statusCheckRollup": rollup.map(|state| json!({"state": state}))}}]}
    })
}

pub(crate) fn status(value: Value) -> PullStatus {
    serde_json::from_value::<RawStatus>(value)
        .unwrap()
        .into_status()
}

#[test]
fn the_batched_query_names_each_pull_request_once() {
    let query = status_query(2);
    assert!(query.starts_with(
        "query RushDinoTaskPulls($o0: String!, $n0: String!, $x0: Int!, $o1: String!, $n1: String!, $x1: Int!)"
    ));
    assert!(query.contains(
        "p1: repository(owner: $o1, name: $n1) { pullRequest(number: $x1) { ...Status } }"
    ));
    assert!(!query.contains("p2:"));
    assert!(query.contains("fragment Status on PullRequest"));
}

#[test]
fn github_states_read_as_a_few_words() {
    let open = status(raw(1, "OPEN", Some("SUCCESS"), Some("APPROVED")));
    assert_eq!(
        (open.stage, open.checks, open.review, open.merge),
        (
            Stage::Open,
            Some(Checks::Passing),
            Some(ReviewDecision::Approved),
            Some(Mergeability::Ready)
        )
    );
    assert_eq!((open.author.as_deref(), open.yours), (Some("octo"), false));
    for (rollup, checks) in [
        ("FAILURE", Some(Checks::Failing)),
        ("ERROR", Some(Checks::Failing)),
        ("PENDING", Some(Checks::Pending)),
        ("EXPECTED", Some(Checks::Pending)),
        ("SOMETHING_NEW", None),
    ] {
        assert_eq!(
            status(raw(1, "OPEN", Some(rollup), None)).checks,
            checks,
            "{rollup}"
        );
    }
    assert_eq!(status(raw(1, "OPEN", None, None)).checks, None);
    for (mergeable, merge_state, merge) in [
        ("CONFLICTING", "CLEAN", Mergeability::Conflicts),
        ("MERGEABLE", "DIRTY", Mergeability::Conflicts),
        ("MERGEABLE", "BEHIND", Mergeability::Behind),
        ("MERGEABLE", "BLOCKED", Mergeability::Blocked),
        ("MERGEABLE", "UNSTABLE", Mergeability::Blocked),
        ("UNKNOWN", "UNKNOWN", Mergeability::Checking),
    ] {
        let mut value = raw(1, "OPEN", None, None);
        value["mergeable"] = json!(mergeable);
        value["mergeStateStatus"] = json!(merge_state);
        assert_eq!(status(value).merge, Some(merge), "{merge_state}");
    }
    let mut draft = raw(1, "OPEN", None, Some("REVIEW_REQUIRED"));
    draft["isDraft"] = json!(true);
    draft["mergeStateStatus"] = json!("DRAFT");
    let draft = status(draft);
    assert_eq!(
        (draft.stage, draft.review, draft.merge),
        (Stage::Draft, Some(ReviewDecision::ReviewRequired), None)
    );
    assert_eq!(status(raw(1, "MERGED", None, None)).stage, Stage::Merged);
    let closed = status(raw(1, "CLOSED", None, Some("CHANGES_REQUESTED")));
    assert_eq!(
        (closed.stage, closed.review, closed.merge),
        (Stage::Closed, Some(ReviewDecision::ChangesRequested), None)
    );
}

#[test]
fn checks_keep_only_web_links() {
    let check = |value: Value| {
        serde_json::from_value::<RawContext>(value)
            .unwrap()
            .into_check()
    };
    assert_eq!(
        check(
            json!({"__typename":"CheckRun","name":"ci","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/acme/app/runs/1"})
        ),
        Some(CheckRun {
            name: "ci".into(),
            state: "failing",
            url: Some("https://github.com/acme/app/runs/1".into())
        })
    );
    assert_eq!(
        check(
            json!({"__typename":"CheckRun","name":"lint","status":"IN_PROGRESS","conclusion":null,"detailsUrl":"javascript:alert(1)"})
        ),
        Some(CheckRun {
            name: "lint".into(),
            state: "pending",
            url: None
        })
    );
    assert_eq!(
        check(json!({"__typename":"CheckRun","name":"docs","status":"COMPLETED","conclusion":"SKIPPED"})).unwrap().state,
        "skipped"
    );
    assert_eq!(
        check(json!({"__typename":"StatusContext","context":"vercel","state":"SUCCESS","targetUrl":"https://vercel.com/x"})).unwrap().state,
        "passing"
    );
    assert_eq!(check(json!({"__typename":"Other"})), None);
}
