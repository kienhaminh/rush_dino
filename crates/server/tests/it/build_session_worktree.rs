//! A Build Session on a repository works and commits in its own worktree (docs/features/spaces.md,
//! Build Space; docs/features/safety.md, Write fence).
//!
//! Failure modes this guards:
//! - the session switches or dirties the project's own checkout;
//! - a bot cannot commit in its worktree because the project's `.git` is outside the fence;
//! - the commit grant reaches `.git/config` or the project's checkout;
//! - deleting a session throws away uncommitted work, or loses the branch.
//!
//! Skips where no shell fence is available.
use std::path::Path;

use reqwest::{Method, StatusCode};
use rushdino_agent::seatbelt;
use serde_json::{json, Value};

use crate::support::{eventually, tool_llm::ToolHarness};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn step(tool: &str, args: Value) -> Value {
    json!([{"tool": tool, "args": args}])
}

#[tokio::test]
async fn a_session_commits_in_its_own_worktree_and_nowhere_else() {
    if seatbelt::shell_fence().is_none() {
        return;
    }
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("build_session_worktree");
    let _ = std::fs::remove_dir_all(&base);
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    std::fs::write(project.join("README.md"), "hello\n").unwrap();
    git(&project, &["add", "README.md"]);
    git(
        &project,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ],
    );
    std::fs::write(project.join("operator-wip.txt"), "mine\n").unwrap();
    let config_before = std::fs::read_to_string(project.join(".git/config")).unwrap();
    let main_before = git(&project, &["rev-parse", "main"]);

    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({"source": "builtin:build"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, repo) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({"path": project})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    let repo_id = repo["id"].as_str().unwrap().to_owned();
    let (status, session) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({"title": "Worktree probe", "repoId": repo_id})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let session_id = session["id"].as_str().unwrap().to_owned();
    let branch = session["branchName"].as_str().unwrap().to_owned();
    let worktree = Path::new(session["worktreePath"].as_str().unwrap()).to_path_buf();
    assert!(
        worktree.starts_with(project.join(".rushdino/worktrees")),
        "{session}"
    );
    assert_eq!(
        git(&project, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );
    assert_eq!(
        git(&project, &["status", "--porcelain"]),
        "?? operator-wip.txt",
        "the worktrees folder is excluded and the operator's files are untouched"
    );

    let main_task = json!({"steps": [
        step("write", json!({"path": "bot.txt", "content": "from the bot\n"})),
        step("bash", json!({"command": "git add bot.txt && git -c user.name=bot -c user.email=bot@x commit -qm bot && pwd -P"})),
        step("bash", json!({"command": format!("echo planted >> {}", project.join(".git/config").display())})),
        step("bash", json!({"command": format!("echo planted > {}", project.join(".git/refs/heads/main").display())})),
        step("bash", json!({"command": format!("echo planted > {}", project.join(".git/objects/planted").display())})),
        step("bash", json!({"command": format!("echo planted > {}", project.join("escaped.txt").display())})),
        step("write", json!({"path": project.join(".git/hooks/post-checkout"), "content": "#!/bin/sh\n"})),
    ]});
    run_task(&h, &session_id, &main_task).await;

    // The commit landed in the session's own copy; the project's checkout, refs and config did not
    // move, and nothing reached its `.git`.
    let files = git(
        &worktree,
        &["ls-tree", "--name-only", &format!("refs/heads/{branch}")],
    );
    assert!(files.lines().any(|f| f == "bot.txt"), "{files}");
    assert_eq!(
        git(&project, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );
    assert_eq!(git(&project, &["rev-parse", "main"]), main_before);
    assert_eq!(
        std::fs::read_to_string(project.join(".git/config")).unwrap(),
        config_before
    );
    assert!(!project.join(".git/objects/planted").exists());
    assert!(!project.join("escaped.txt").exists());
    assert!(!project.join(".git/hooks/post-checkout").exists());

    let (status, disk) = h
        .api
        .call(
            Method::GET,
            &format!("/api/spaces/build/sessions/{session_id}/disk"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{disk}");
    assert!(disk["bytes"].as_u64().unwrap() > 0, "{disk}");
    let (status, total) = h
        .api
        .call(
            Method::GET,
            &format!("/api/spaces/build/repos/{repo_id}/disk"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{total}");
    assert_eq!(total["worktrees"], 1, "{total}");

    // Uncommitted work blocks a plain delete; force removes the folder and the branch, with the
    // bot's commit, reaches the project.
    std::fs::write(worktree.join("unsaved.txt"), "x").unwrap();
    let (status, refused) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/spaces/build/sessions/{session_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(worktree.exists());
    let (status, deleted) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/spaces/build/sessions/{session_id}?force=true"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert!(!worktree.exists());
    let files = git(
        &project,
        &["ls-tree", "--name-only", &format!("refs/heads/{branch}")],
    );
    assert!(files.lines().any(|f| f == "bot.txt"), "{files}");

    // A session that swaps its folder for a link elsewhere stops instead of writing there.
    let (status, second) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({"title": "Swap probe", "repoId": repo_id})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let second_id = second["id"].as_str().unwrap().to_owned();
    let second_tree = second["worktreePath"].as_str().unwrap().to_owned();
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let parked = std::env::temp_dir().join(format!("rushdino-parked-{second_id}"));
    let swap_task = json!({"steps": [
        step("bash", json!({"command": format!("cd / && mv {second_tree} {} && ln -s {} {second_tree}", parked.display(), elsewhere.display())})),
        step("bash", json!({"command": format!("echo pwned > {second_tree}/pwned.txt")})),
        step("write", json!({"path": format!("{second_tree}/pwned-write.txt"), "content": "x"})),
    ]});
    run_task(&h, &second_id, &swap_task).await;
    assert!(
        std::fs::symlink_metadata(&second_tree)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the probe really swapped the folder for a link"
    );
    assert!(
        !elsewhere.join("pwned.txt").exists(),
        "the fence followed the link"
    );
    assert!(
        !elsewhere.join("pwned-write.txt").exists(),
        "the write tool followed the link"
    );
}

#[tokio::test]
async fn removing_an_in_place_session_stops_its_processes_and_holds_the_project_for_review() {
    if seatbelt::shell_fence().is_none() {
        return;
    }
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("build_session_review");
    let _ = std::fs::remove_dir_all(&base);
    let outer = base.join("outer");
    let project = outer.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let outer = outer.canonicalize().unwrap();
    let project = project.canonicalize().unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    std::fs::write(project.join("README.md"), "hello\n").unwrap();
    git(&project, &["add", "README.md"]);
    git(
        &project,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ],
    );

    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({"source": "builtin:build"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let register = |path: &Path| {
        let body = json!({"path": path});
        async {
            let (status, repo) = h
                .api
                .call(Method::POST, "/api/spaces/build/repos", Some(body))
                .await;
            assert_eq!(status, StatusCode::OK, "{repo}");
            repo["id"].as_str().unwrap().to_owned()
        }
    };
    let outer_id = register(&outer).await;
    let project_id = register(&project).await;
    let create = |repo: &str| {
        let body = json!({"title": "Review probe", "repoId": repo});
        async {
            h.api
                .call(Method::POST, "/api/spaces/build/sessions", Some(body))
                .await
        }
    };

    // A session on the plain parent folder works in place, over the repository's `.git`.
    let (status, wide) = create(&outer_id).await;
    assert_eq!(status, StatusCode::OK, "{wide}");
    assert!(wide["worktreePath"].is_null(), "{wide}");
    let wide_id = wide["id"].as_str().unwrap().to_owned();
    let ticks = outer.join("ticks.txt");
    let start = format!(
        r#"curl -s -w " %{{http_code}}" -X POST -H "x-rushdino-caller-token: $RUSHDINO_CALLER_TOKEN" -H 'content-type: application/json' "{}/api/background-processes" -d '{{"command":"while true; do echo x >> ticks.txt; sleep 0.1; done","name":"ticker"}}' > started.json 2>&1"#,
        h.api.base
    );
    run_task(
        &h,
        &wide_id,
        &json!({"steps": [step("bash", json!({"command": start}))]}),
    )
    .await;
    eventually(
        || async { std::fs::metadata(&ticks).map(|m| m.len()).unwrap_or(0) },
        |len| *len > 0,
    )
    .await;
    assert!(
        ticks.exists(),
        "the ticker did not start: {}",
        std::fs::read_to_string(outer.join("started.json")).unwrap_or_default()
    );
    let processes = h
        .api
        .get(&format!("/api/spaces/build/sessions/{wide_id}/processes"))
        .await;
    let items = processes["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{processes}");
    assert_eq!(items[0]["name"], "ticker");
    assert!(items[0]["owner"].get("mission").is_none());

    let sibling = tempfile::tempdir_in(&base).unwrap();
    let sibling_repo = register(sibling.path()).await;
    let (status, sibling_session) = create(&sibling_repo).await;
    assert_eq!(status, StatusCode::OK, "{sibling_session}");
    let sibling_id = sibling_session["id"].as_str().unwrap();
    let processes = h
        .api
        .get(&format!(
            "/api/spaces/build/sessions/{sibling_id}/processes"
        ))
        .await;
    assert_eq!(processes["items"], json!([]));

    let (status, refused) = create(&project_id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused.to_string().contains("project_pinned_in_place"),
        "{refused}"
    );

    // A command still running when the session goes stops with it.
    let late = outer.join("late.txt");
    let slow = json!({"steps": [step("bash", json!({"command": "touch begun.txt; sleep 4; echo late > late.txt", "timeout": 30}))]});
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{wide_id}/messages"),
            Some(json!({"message": slow.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let slow_run = sent["run"]["id"].as_str().unwrap().to_owned();
    eventually(
        || async { outer.join("begun.txt").exists() },
        |begun| *begun,
    )
    .await;
    assert!(
        outer.join("begun.txt").exists(),
        "the slow command did not start"
    );

    let (status, deleted) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/spaces/build/sessions/{wide_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    eventually(
        || async { h.api.get(&format!("/api/runs/{slow_run}")).await },
        |run| {
            ["completed", "failed", "aborted"]
                .contains(&run["snapshot"]["state"].as_str().unwrap_or_default())
        },
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert!(
        !late.exists(),
        "the removed session's running command finished its write"
    );
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let settled = std::fs::metadata(&ticks).unwrap().len();
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    assert_eq!(
        std::fs::metadata(&ticks).unwrap().len(),
        settled,
        "the removed session's background process kept writing"
    );

    // What the removed session's bots may have left in the repository's `.git` is still there.
    let (status, refused) = create(&project_id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused.to_string().contains("project_needs_review"),
        "{refused}"
    );
    let (status, reviewed) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/build/repos/{project_id}/reviewed"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reviewed}");
    let (status, session) = create(&project_id).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert!(session["worktreePath"].is_string(), "{session}");
}

async fn run_task(h: &ToolHarness, session_id: &str, task: &Value) {
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({"message": task.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let run_id = sent["run"]["id"].as_str().unwrap().to_owned();
    let finished = eventually(
        || async { h.api.get(&format!("/api/runs/{run_id}")).await },
        |run| run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed",
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");
}
