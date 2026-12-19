use super::*;

fn status(stage: Stage) -> PullStatus {
    let value = crate::github::pulls::tests::raw(
        1,
        match stage {
            Stage::Merged => "MERGED",
            Stage::Closed => "CLOSED",
            Stage::Open | Stage::Draft => "OPEN",
        },
        None,
        None,
    );
    let mut status = crate::github::pulls::tests::status(value);
    status.stage = stage;
    status.merge = None;
    status
}

#[test]
fn each_pull_request_is_asked_once() {
    let links = [
        "https://github.com/a/b/pull/1",
        "https://github.com/a/b/pull/1",
        "https://github.com/a/b/issues/2",
        "https://github.com/a/b/pull/3",
    ];
    let pulls = unique_pulls(links.into_iter());
    let urls: Vec<&str> = pulls.iter().map(|(url, _)| url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://github.com/a/b/pull/1",
            "https://github.com/a/b/pull/3"
        ]
    );
    let many: Vec<String> = (1..=MAX_PULLS + 5)
        .map(|n| format!("https://github.com/a/b/pull/{n}"))
        .collect();
    assert_eq!(
        unique_pulls(many.iter().map(String::as_str)).len(),
        MAX_PULLS
    );
}

#[test]
fn only_changes_worth_knowing_are_noted() {
    let open = status(Stage::Open);
    assert!(changes(&open, &open).is_empty());

    let mut failing = open.clone();
    failing.checks = Some(Checks::Failing);
    let mut pending = open.clone();
    pending.checks = Some(Checks::Pending);
    let mut passing = open.clone();
    passing.checks = Some(Checks::Passing);
    assert_eq!(changes(&pending, &failing), ["has failing checks"]);
    assert_eq!(changes(&failing, &failing), Vec::<&str>::new());
    assert!(changes(&pending, &passing).is_empty());
    assert_eq!(changes(&failing, &passing), ["passes its checks again"]);

    let mut approved = open.clone();
    approved.review = Some(ReviewDecision::Approved);
    let mut asked = open.clone();
    asked.review = Some(ReviewDecision::ChangesRequested);
    assert_eq!(changes(&open, &approved), ["was approved"]);
    assert_eq!(changes(&approved, &asked), ["got a request for changes"]);
    assert!(changes(&approved, &open).is_empty());

    let mut conflicts = open.clone();
    conflicts.merge = Some(Mergeability::Conflicts);
    assert_eq!(changes(&open, &conflicts), ["has merge conflicts"]);

    let draft = status(Stage::Draft);
    let closed = status(Stage::Closed);
    assert_eq!(changes(&draft, &open), ["is ready for review"]);
    assert_eq!(changes(&open, &draft), ["went back to draft"]);
    assert_eq!(changes(&open, &closed), ["was closed without merging"]);
    assert_eq!(changes(&closed, &open), ["was reopened"]);

    let mut closed_failing = closed.clone();
    closed_failing.checks = Some(Checks::Failing);
    assert!(changes(&closed, &closed_failing).is_empty());
}
