//! Main-led Build Session turns.

use reqwest::{Method, StatusCode};
use serde_json::json;

use crate::support::{eventually, mock_provider};

#[tokio::test]
async fn project_messages_start_main_with_the_session_context() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("I reviewed the invoice flow.".to_owned());
    let (api, _state) = mock_provider::setup_with_state(home.path(), mock.clone()).await;

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");

    // Folder browser lists child directories on the machine and flags git repos.
    std::fs::create_dir_all(repo_dir.path().join("child-git/.git")).unwrap();
    let encoded_root =
        url::form_urlencoded::byte_serialize(repo_dir.path().to_string_lossy().as_bytes())
            .collect::<String>();
    let listing = api
        .get(&format!("/api/spaces/build/folders?path={encoded_root}"))
        .await;
    assert_eq!(
        listing["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "child-git")
            .and_then(|entry| entry["isGitRepo"].as_bool()),
        Some(true)
    );

    let (status, repo) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": repo_dir.path(), "name": "payments-core" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    let repo_id = repo["id"].as_str().unwrap();

    // Only a GitHub repository URL is cloned; anything else is refused before git runs.
    let (status, refused) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "url": "https://gitlab.com/acme/app", "cloneInto": repo_dir.path().join("clone") })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(!repo_dir.path().join("clone").exists());

    let (status, renamed) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/build/repos/{repo_id}"),
            Some(json!({ "name": "payments" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "payments");

    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Invoice retries", "repoId": repo_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let session_id = session["id"].as_str().unwrap();
    let by_project = api
        .get(&format!("/api/spaces/build/sessions?repoId={repo_id}"))
        .await;
    assert_eq!(by_project["items"][0]["id"], session_id);
    let projects = api.get("/api/spaces/build/repos").await;
    assert_eq!(projects["items"][0]["sessionCount"], 1);

    // A pin is kept on the row and leaves updatedAt, so list order, untouched.
    let (status, pinned) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/sessions/{session_id}/pin"),
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    let pinned_at = pinned["pinnedAt"].as_str().unwrap().to_owned();
    assert_eq!(pinned["updatedAt"], session["updatedAt"]);
    let (_, repinned) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/sessions/{session_id}/pin"),
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_eq!(repinned["pinnedAt"], pinned_at.as_str());
    let (status, repo_pin) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/repos/{repo_id}/pin"),
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo_pin}");
    assert!(repo_pin["pinnedAt"].is_string());
    assert_eq!(repo_pin["updatedAt"], projects["items"][0]["updatedAt"]);
    let (_, unpinned) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/sessions/{session_id}/pin"),
            Some(json!({ "pinned": false })),
        )
        .await;
    assert!(unpinned.get("pinnedAt").is_none(), "{unpinned}");
    let listed = api.get("/api/spaces/build/sessions").await;
    assert!(listed["items"][0].get("pinnedAt").is_none());
    let (status, _) = api
        .call(
            Method::PUT,
            "/api/spaces/build/sessions/missing/pin",
            Some(json!({ "pinned": true })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let message = "Review the invoice retry flow.";
    let (status, sent) = api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({ "message": message })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["session"]["status"], "analyzing");
    let run_id = sent["run"]["id"].as_str().unwrap();
    let finished = eventually(
        || async { api.get(&format!("/api/runs/{run_id}")).await },
        |run| run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed",
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");

    let expected = format!(
        "[Build Session: {session_id} | Project: payments | Repo: {} | Branch: main | Mission: {} | Board label: build:{session_id}]\n\n{message}",
        repo_dir.path().canonicalize().unwrap().display(),
        session["missionId"].as_str().unwrap(),
    );
    assert!(
        mock.requests.lock().unwrap().iter().any(|body| {
            body["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|entry| {
                    entry["role"] == "user"
                        && entry["content"]
                            .as_str()
                            .is_some_and(|text| text.contains(&expected))
                })
            })
        }),
        "Main's provider request should contain the Build Session header and operator message"
    );
}

#[tokio::test]
async fn the_inspector_reads_the_session_branch_changes_from_git() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let repo = repo_dir.path();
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
    };
    git(&["init", "--quiet", "--initial-branch=dev"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "init"]);

    let mock = mock_provider::Mock::new("ok".to_owned());
    let (api, _state) = mock_provider::setup_with_state(home.path(), mock).await;
    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, project) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": repo })),
        )
        .await;
    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Edit a", "repoId": project["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["baseBranch"], "dev");
    assert!(session["branchName"]
        .as_str()
        .unwrap()
        .starts_with("build/edit-a-"));

    // Only commits on the branch count, made in the session's own working copy; an uncommitted
    // edit does not.
    let worktree = std::path::PathBuf::from(session["worktreePath"].as_str().unwrap());
    std::fs::write(worktree.join("a.txt"), "one\n2\nthree\n").unwrap();
    let in_worktree = std::process::Command::new("git")
        .args([
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=a",
            "-c",
            "commit.gpgsign=false",
        ])
        .arg("-C")
        .arg(&worktree)
        .args(["commit", "--quiet", "-am", "edit"])
        .output()
        .unwrap();
    assert!(
        in_worktree.status.success(),
        "{}",
        String::from_utf8_lossy(&in_worktree.stderr)
    );
    std::fs::write(worktree.join("draft.txt"), "wip").unwrap();
    std::fs::write(repo.join("draft.txt"), "wip").unwrap();

    let id = session["id"].as_str().unwrap();
    let status = api
        .get(&format!("/api/spaces/build/sessions/{id}/git"))
        .await;
    assert_eq!(status["changes"]["state"], "ready", "{status}");
    assert_eq!(status["changes"]["totalFiles"], 1);
    assert_eq!(
        status["changes"]["files"][0],
        json!({ "path": "a.txt", "added": 2, "deleted": 1 })
    );
    // No `origin`, so there is no pull request to look up.
    assert_eq!(
        status["pullRequest"],
        json!({ "state": "unavailable", "reason": "no_github_remote" })
    );

    // The side panel lists files with `.gitignore` honoured, reads one and shows its diff.
    std::fs::write(repo.join(".gitignore"), "build/\n").unwrap();
    std::fs::create_dir_all(repo.join("build")).unwrap();
    std::fs::write(repo.join("build/out.js"), "x").unwrap();
    let tree = api
        .get(&format!("/api/spaces/build/sessions/{id}/tree"))
        .await;
    assert_eq!(tree["source"], "git", "{tree}");
    assert_eq!(tree["files"], json!([".gitignore", "a.txt", "draft.txt"]));
    let file = api
        .get(&format!("/api/spaces/build/sessions/{id}/file?path=a.txt"))
        .await;
    // The file view still reads the project's own checkout; the side panel moves to the
    // session's working copy separately.
    assert_eq!(file["content"], "one\ntwo\n");
    let diff = api
        .get(&format!("/api/spaces/build/sessions/{id}/diff?path=a.txt"))
        .await;
    assert!(
        diff["patch"].as_str().unwrap().contains("-two\n+2\n+three"),
        "{diff}"
    );
    for refused in ["../escape", ".git/config", "%2Fetc%2Fpasswd"] {
        let (status, body) = api
            .call(
                Method::GET,
                &format!("/api/spaces/build/sessions/{id}/file?path={refused}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}: {body}");
    }

    // A 1×1 grayscale PNG.
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\
        \x08\x00\x00\x00\x00\x3a\x7e\x9b\x55\x00\x00\x00\x0aIDAT\x78\x9c\x63\x60\
        \x00\x00\x00\x02\x00\x01\x48\xaf\xa4\x71\x00\x00\x00\x00IEND\xae\x42\x60\x82";
    std::fs::write(repo.join("pixel.PNG"), png).unwrap();
    let raw = format!("/api/spaces/build/sessions/{id}/raw?path=");
    let image = api.get_raw(&format!("{raw}pixel.PNG")).await;
    assert_eq!(image.status(), StatusCode::OK);
    for (header, value) in [
        ("content-type", "image/png"),
        ("x-content-type-options", "nosniff"),
        ("content-disposition", "inline"),
        ("content-security-policy", "sandbox"),
        ("cache-control", "no-store"),
    ] {
        assert_eq!(image.headers()[header], value, "{header}");
    }
    assert_eq!(image.bytes().await.unwrap().as_ref(), png);

    std::fs::write(repo.join("vector.svg"), "<svg/>").unwrap();
    std::fs::write(repo.join("fake.png"), "plain text").unwrap();
    for refused in [
        "a.txt",
        "vector.svg",
        "fake.png",
        "../escape",
        ".git/config",
        "missing.png",
    ] {
        let response = api.get_raw(&format!("{raw}{refused}")).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{refused}");
    }
}

#[tokio::test]
async fn the_overview_route_counts_the_session_tasks_by_thread() {
    let home = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("ok".to_owned());
    let (api, state) = mock_provider::setup_with_state(home.path(), mock).await;
    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, project) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": folder.path() })),
        )
        .await;
    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Fix composer", "repoId": project["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let id = session["id"].as_str().unwrap();

    let empty = api
        .get(&format!("/api/spaces/build/sessions/{id}/overview"))
        .await;
    assert_eq!(
        empty,
        json!({
            "running": [],
            "progress": { "done": 0, "total": 0, "review": 0, "blocked": 0, "threadsOpen": 0 },
            "threads": [],
            "other": null
        })
    );

    let pool = state.pool();
    sqlx::query("INSERT INTO build_threads (id, session_id, name, description) VALUES ('ime', ?1, 'IME composition', 'Ignore ⌘↵ while composing.')")
        .bind(id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    for (task, status, labels, position) in [
        (
            "i1",
            "done",
            json!([format!("build:{id}"), "build-thread:ime"]),
            0,
        ),
        (
            "i2",
            "review",
            json!([format!("build:{id}"), "build-thread:ime"]),
            1,
        ),
        ("o1", "backlog", json!([format!("build:{id}")]), 2),
        ("x1", "in_progress", json!(["build:another"]), 3),
    ] {
        sqlx::query(
            "INSERT INTO bot_tasks (id, title, status, assigned_agent, position, labels_json, created_at, updated_at) \
             VALUES (?1, ?1, ?2, 'build-reviewer', ?3, ?4, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .bind(task)
        .bind(status)
        .bind(position)
        .bind(labels.to_string())
        .execute(pool.as_ref())
        .await
        .unwrap();
    }

    let overview = api
        .get(&format!("/api/spaces/build/sessions/{id}/overview"))
        .await;
    assert_eq!(
        overview["progress"],
        json!({ "done": 1, "total": 3, "review": 1, "blocked": 0, "threadsOpen": 1 })
    );
    assert_eq!(
        overview["running"],
        json!([{ "id": "i2", "title": "i2", "status": "review", "assignedAgent": "build-reviewer", "threadId": "ime" }])
    );
    assert_eq!(overview["threads"][0]["state"], "moving");
    assert_eq!(overview["threads"][0]["done"], 1);
    assert_eq!(overview["threads"][0]["total"], 2);
    assert_eq!(overview["other"]["state"], "not_started");
    assert_eq!(overview["other"]["tasks"][0]["id"], "o1");

    let (status, _) = api
        .call(
            Method::GET,
            "/api/spaces/build/sessions/nope/overview",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Dino's real turn in a Build Session carries `main` and the session's mission, so its
/// `create_thread` passes the writer rule (docs/features/spaces.md#threads-and-progress).
#[tokio::test]
async fn dino_names_a_thread_from_its_own_build_session_turn() {
    let home = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let harness = crate::support::tool_llm::ToolHarness::start(home.path(), |_| {}).await;
    let api = &harness.api;
    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, project) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": folder.path() })),
        )
        .await;
    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Fix composer", "repoId": project["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let id = session["id"].as_str().unwrap();

    let call = json!({
        "tool": "build_space",
        "args": { "action": "create_thread", "id": id, "name": "Upload state" }
    });
    let (status, run) = api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{id}/messages"),
            Some(json!({ "message": call.to_string() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let waited = api
        .get(&format!(
            "/api/runs/{}/wait?timeoutMs=30000&requireTerminal=true",
            run["run"]["id"].as_str().unwrap_or_else(|| panic!("{run}"))
        ))
        .await;
    assert_eq!(waited["state"], "completed", "{waited}");

    let overview = api
        .get(&format!("/api/spaces/build/sessions/{id}/overview"))
        .await;
    assert_eq!(overview["threads"][0]["name"], "Upload state", "{overview}");
    harness.stop().await;
}
