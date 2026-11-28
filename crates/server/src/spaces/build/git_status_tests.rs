use super::*;

#[test]
fn only_plain_branch_names_reach_git_and_gh() {
    for ok in [
        "main",
        "dev",
        "build/fix-upload-ab12cd",
        "release/0.9.2",
        "a_b",
    ] {
        assert!(is_safe_branch(ok), "{ok}");
    }
    for bad in [
        "",
        "-x",
        "--output=/tmp/x",
        "main..dev",
        "a b",
        "a\nb",
        "/main",
        "main/",
        "x.lock",
        "HEAD@{1}",
        "a//b",
        ".hidden",
        "a;rm",
    ] {
        assert!(!is_safe_branch(bad), "{bad:?}");
    }
}

#[test]
fn numstat_counts_lines_and_marks_binary_files() {
    let files = parse_numstat("9\t3\tweb/a.tsx\0-\t-\tlogo.png\x003\t0\tpath with\ttab.md\0");
    assert_eq!(
        files,
        vec![
            FileChange {
                path: "web/a.tsx".into(),
                added: Some(9),
                deleted: Some(3)
            },
            FileChange {
                path: "logo.png".into(),
                added: None,
                deleted: None
            },
            FileChange {
                path: "path with\ttab.md".into(),
                added: Some(3),
                deleted: Some(0)
            },
        ]
    );
}

#[test]
fn gh_pull_request_maps_checks_and_each_reviewers_verdict() {
    let raw: GhPullRequest = serde_json::from_value(serde_json::json!({
        "number": 491,
        "title": "Fix composer upload",
        "url": "https://github.com/acme/app/pull/491",
        "state": "OPEN",
        "isDraft": false,
        "mergeable": "MERGEABLE",
        "mergeStateStatus": "CLEAN",
        "headRefName": "build/fix",
        "baseRefName": "dev",
        "reviews": [
            {"author": {"login": "tri"}, "state": "CHANGES_REQUESTED", "submittedAt": "t1"},
            {"author": {"login": "tri"}, "state": "APPROVED", "submittedAt": "t2"},
            {"author": {"login": "tri"}, "state": "COMMENTED", "submittedAt": "t3"},
            {"author": {"login": "you"}, "state": "COMMENTED", "submittedAt": "t4"},
            {"author": {"login": "draft"}, "state": "PENDING"}
        ],
        "statusCheckRollup": [
            {"__typename": "CheckRun", "name": "web", "workflowName": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": "https://github.com/acme/app/runs/1", "startedAt": "s", "completedAt": "c"},
            {"__typename": "CheckRun", "name": "server", "status": "IN_PROGRESS", "conclusion": "", "detailsUrl": "javascript:alert(1)"},
            {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE"},
            {"__typename": "StatusContext", "context": "deploy", "state": "PENDING", "targetUrl": "https://example.com"}
        ]
    }))
    .unwrap();
    let pr = pull_request_from(raw);
    assert_eq!(pr.state, "open");
    assert_eq!(pr.merge_state, "clean");
    let results: Vec<_> = pr
        .checks
        .iter()
        .map(|c| (c.name.as_str(), c.result))
        .collect();
    assert_eq!(
        results,
        [
            ("web", "passed"),
            ("server", "pending"),
            ("lint", "failed"),
            ("deploy", "pending")
        ]
    );
    assert_eq!(pr.checks[1].url, None, "only https links are passed on");
    let reviews: Vec<_> = pr
        .reviews
        .iter()
        .map(|r| (r.author.as_str(), r.state.as_str()))
        .collect();
    assert_eq!(reviews, [("tri", "approved"), ("you", "commented")]);
}

/// A bot can make the folder a fake partial clone whose promisor remote "fetches" a missing
/// object by running a command; reading the changes must never run it.
#[tokio::test]
async fn a_planted_promisor_remote_never_runs() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let marker = repo.join("PWNED");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.email=a@b",
                "-c",
                "user.name=x",
                "-c",
                "commit.gpgsign=false",
            ])
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "init"]);
    git(&["checkout", "--quiet", "-b", "build/x"]);
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();
    git(&["commit", "--quiet", "-am", "edit"]);
    let blob = git(&["rev-parse", "build/x:a.txt"]);
    std::fs::remove_file(repo.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
    git(&["config", "core.repositoryformatversion", "1"]);
    git(&["config", "extensions.partialClone", "origin"]);
    git(&["config", "remote.origin.promisor", "true"]);
    git(&["config", "remote.origin.url", repo.to_str().unwrap()]);
    let upload = format!("touch {}; false", marker.display());
    git(&["config", "remote.origin.uploadpack", &upload]);

    let _ = read_changes(repo, "main", "build/x").await;
    assert!(!marker.exists(), "git ran the planted promisor command");
}
