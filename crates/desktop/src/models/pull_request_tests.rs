use serde_json::json;

use super::*;

fn status(value: serde_json::Value) -> PullStatus {
    let mut base = json!({
        "url": "https://github.com/acme/app/pull/7", "number": 7, "title": "Fix",
        "stage": "open", "checks": null, "review": null, "merge": null,
        "author": "dino", "yours": false, "base": "main", "head": "fix",
        "sha": "a".repeat(40), "updatedAt": "2026-12-18T10:00:00Z"
    });
    for (key, value) in value.as_object().unwrap() {
        base[key] = value.clone();
    }
    serde_json::from_value(base).unwrap()
}

#[test]
fn summary_says_the_most_pressing_thing_first() {
    let cases = [
        (
            json!({"stage": "merged", "checks": "failing"}),
            "Merged",
            PullLook::Good,
        ),
        (json!({"stage": "closed"}), "Closed", PullLook::Quiet),
        (
            json!({"stage": "draft", "checks": "failing"}),
            "Draft",
            PullLook::Quiet,
        ),
        (
            json!({"merge": "conflicts", "checks": "failing"}),
            "Conflicts",
            PullLook::Bad,
        ),
        (
            json!({"checks": "failing", "review": "changes_requested"}),
            "Checks failing",
            PullLook::Bad,
        ),
        (
            json!({"review": "changes_requested", "merge": "ready"}),
            "Changes requested",
            PullLook::Attention,
        ),
        (
            json!({"merge": "ready", "checks": "passing"}),
            "Ready to merge",
            PullLook::Good,
        ),
        (
            json!({"checks": "pending", "merge": "behind"}),
            "Checks running",
            PullLook::Running,
        ),
        (
            json!({"merge": "behind", "review": "review_required"}),
            "Behind base",
            PullLook::Attention,
        ),
        (
            json!({"review": "review_required", "merge": "blocked"}),
            "Needs review",
            PullLook::Attention,
        ),
        (
            json!({"review": "approved", "merge": "blocked"}),
            "Approved",
            PullLook::Good,
        ),
        (json!({"merge": "checking"}), "Checking", PullLook::Running),
        (json!({"merge": "blocked"}), "Blocked", PullLook::Attention),
        (json!({}), "Open", PullLook::Quiet),
    ];
    for (fields, label, look) in cases {
        assert_eq!(status(fields.clone()).summary(), (label, look), "{fields}");
    }
}

#[test]
fn unknown_values_read_as_unknown_not_as_a_failed_load() {
    let pull = status(json!({"stage": "queued", "checks": "flaky", "merge": "later"}));
    assert_eq!(pull.stage, None);
    assert_eq!(pull.checks, None);
    assert_eq!(pull.summary(), ("Open", PullLook::Quiet));

    let tracked: TrackedPulls = serde_json::from_value(json!({
        "account": {"login": "kien", "source": "github_cli"},
        "error": null, "refreshedAt": "2026-12-18T10:00:00Z",
        "pulls": {"https://github.com/acme/app/pull/7": {
            "url": "https://github.com/acme/app/pull/7", "number": 7, "stage": "open"
        }}
    }))
    .unwrap();
    assert_eq!(tracked.account.unwrap().login, "kien");
    assert_eq!(tracked.pulls.len(), 1);
}

fn detail(value: serde_json::Value) -> PullDetail {
    let mut base = json!({
        "title": "Fix", "head": "fix", "base": "main", "sha": "a".repeat(40),
        "state": "open", "draft": false, "merged": false,
        "mergeable": true, "mergeableState": "clean"
    });
    for (key, value) in value.as_object().unwrap() {
        base[key] = value.clone();
    }
    serde_json::from_value(base).unwrap()
}

#[test]
fn merging_is_offered_only_for_an_open_clean_pull_request() {
    let pull = detail(json!({}));
    assert!(pull.merge_blocked().is_none());
    // An older server's answer still reads, without review support.
    assert!(!pull.supports_review());
    for (key, value) in [
        ("mergeable", json!(null)),
        ("mergeable", json!(false)),
        ("mergeableState", json!("blocked")),
        ("mergeableState", json!("behind")),
        ("mergeableState", json!("unknown")),
        ("draft", json!(true)),
        ("merged", json!(true)),
        ("state", json!("closed")),
    ] {
        assert!(
            detail(json!({key: value})).merge_blocked().is_some(),
            "{key}"
        );
    }
}

#[test]
fn conversation_mixes_reviews_and_comments_oldest_first() {
    let pull = detail(json!({
        "status": {"url": "u", "number": 7, "stage": "open"},
        "reviews": [
            {"author": "ana", "state": "approved", "body": "", "at": "2026-12-18T10:05:00Z"},
            {"author": "bo", "state": "commented", "body": "  ", "at": "2026-12-18T10:01:00Z"},
            {"author": "bo", "state": "pending", "body": "draft", "at": null},
            {"author": "cy", "state": "changes_requested", "body": "Rename it", "at": "2026-12-18T10:02:00Z"}
        ],
        "comments": [{"author": "dino", "body": " Done ", "at": "2026-12-18T10:03:00Z"}]
    }));
    assert!(pull.supports_review());
    let events = pull.conversation();
    let said: Vec<_> = events
        .iter()
        .map(|event| (event.author.as_str(), event.verb, event.body.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("cy", "requested changes", "Rename it"),
            ("dino", "commented", "Done"),
            ("ana", "approved", ""),
        ]
    );
}

#[test]
fn description_drops_hidden_comments() {
    let pull = detail(json!({
        "body": "<!-- marker: {\"a\":1} -->\n_Requested by Kien_\n\nBody <!-- inline --> text\n<!-- open"
    }));
    assert_eq!(pull.description(), "_Requested by Kien_\n\nBody  text");
}

#[test]
fn reads_repo_and_number_from_pull_request_links_only() {
    assert_eq!(
        pull_repo_and_number("https://github.com/acme/app/pull/12"),
        Some(("acme/app".to_owned(), 12))
    );
    for url in [
        "https://github.com/acme/app/pull/12/files",
        "https://github.com/acme/app/issues/12",
        "https://github.com/acme/app/pull/0",
        "https://gitlab.com/acme/app/pull/12",
        "https://github.com//app/pull/12",
    ] {
        assert_eq!(pull_repo_and_number(url), None, "{url}");
    }
}

#[test]
fn lede_is_the_first_paragraph_cut_at_a_word() {
    let pull = detail(json!({
        "body": "<!-- marker -->\n\nGuards uploads and the IME.\n\n- Disable Send\n- Ignore Enter"
    }));
    assert_eq!(
        pull.lede(200),
        ("Guards uploads and the IME.".to_owned(), true)
    );
    assert_eq!(pull.lede(14), ("Guards uploads…".to_owned(), true));
    let short = detail(json!({"body": "Only this."}));
    assert_eq!(short.lede(200), ("Only this.".to_owned(), false));
    assert_eq!(detail(json!({})).lede(200), (String::new(), false));
}

#[test]
fn checks_and_conversation_sum_up_in_a_few_words() {
    let checks = |states: &[&str]| {
        detail(json!({"checkRuns": states.iter().map(|s| json!({"name": "c", "state": s})).collect::<Vec<_>>()}))
            .checks_summary()
    };
    assert_eq!(checks(&[]), None);
    assert_eq!(
        checks(&["passing", "failing", "pending"]),
        Some(("1 of 3 failing".to_owned(), PullLook::Bad))
    );
    assert_eq!(
        checks(&["passing", "pending"]),
        Some(("1 of 2 running".to_owned(), PullLook::Running))
    );
    assert_eq!(
        checks(&["passing", "skipped"]),
        Some(("2 passed".to_owned(), PullLook::Good))
    );

    let pull = detail(json!({
        "reviews": [
            {"author": "ana", "state": "approved", "body": ""},
            {"author": "bo", "state": "commented", "body": "Nice"}
        ],
        "comments": [{"author": "cy", "body": "Done", "at": "x"}]
    }));
    assert_eq!(
        pull.conversation_summary().as_deref(),
        Some("1 approval, 2 comments")
    );
    assert_eq!(detail(json!({})).conversation_summary(), None);
}
