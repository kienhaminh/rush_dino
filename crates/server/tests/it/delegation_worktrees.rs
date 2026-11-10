//! Delegated project work is isolated from the caller's working copy.
//! The provider runs real shell commands; Git repositories and homes are disposable.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use rushdino_agent::delegation_worktrees::{
    claim, create, finish, format_list_line, gc, list, worktree_limit,
};
use serde_json::json;

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git output")
}

fn worktrees(repo: &Path) -> Vec<PathBuf> {
    git(repo, &["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|line| line.strip_prefix("worktree ").map(PathBuf::from))
        .collect()
}

#[test]
fn worktree_list_shows_owner_branch_and_state() {
    let repo = tempfile::tempdir_in(Path::new(env!("CARGO_TARGET_TMPDIR"))).expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(repo.path(), &["commit", "-qm", "initial", "--allow-empty"]);
    let worktree = claim(repo.path(), "assignment-one", None, "teammate-a").unwrap();
    let lease_file = repo
        .path()
        .join(".git/rushdino-delegations/leases")
        .join(worktree.path.file_name().unwrap());
    assert_eq!(
        std::fs::read_to_string(&lease_file).unwrap(),
        "assignment-one"
    );

    let entries = list(repo.path()).unwrap();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.worktree.owner, "teammate-a");
    assert_eq!(entry.worktree.assignment_id, "assignment-one");
    assert_eq!(entry.worktree.branch, worktree.branch);
    assert_eq!(
        entry.worktree.branch,
        git(&worktree.path, &["branch", "--show-current"]).trim()
    );
    assert!(!entry.dirty);
    assert!(
        !entry.merged,
        "a fresh unused worktree has no commits beyond the source snapshot"
    );
    assert_eq!(
        format_list_line(entry),
        format!(
            "teammate-a  assignment-one  {}  clean  unmerged  {}",
            worktree.branch,
            worktree.path.display()
        )
    );

    std::fs::write(worktree.path.join("change.txt"), "assignment change\n").unwrap();
    let dirty = list(repo.path()).unwrap();
    assert!(dirty[0].dirty);
    assert!(
        !dirty[0].merged,
        "uncommitted changes on a fresh worktree remain unmerged"
    );
    assert_eq!(
        format_list_line(&dirty[0]),
        format!(
            "teammate-a  assignment-one  {}  dirty  unmerged  {}",
            worktree.branch,
            worktree.path.display()
        )
    );
    finish(repo.path(), &worktree.path, "assignment change")
        .unwrap()
        .expect("committed assignment change");
    let unmerged = list(&worktree.path).unwrap();
    assert!(!unmerged[0].dirty);
    assert!(
        !unmerged[0].merged,
        "compare against the main checkout's HEAD"
    );
    assert_eq!(
        format_list_line(&unmerged[0]),
        format!(
            "teammate-a  assignment-one  {}  clean  unmerged  {}",
            worktree.branch,
            worktree.path.display()
        )
    );
    git(repo.path(), &["merge", "--ff-only", &worktree.branch]);
    let merged = list(&worktree.path).unwrap();
    assert!(!merged[0].dirty);
    assert!(merged[0].merged);
    let merged_line = format_list_line(&merged[0]);
    assert_eq!(
        merged_line,
        format!(
            "teammate-a  assignment-one  {}  clean  merged  {}",
            worktree.branch,
            worktree.path.display()
        )
    );
    std::fs::write(worktree.path.join("later.txt"), "uncommitted\n").unwrap();
    let dirty_merged = list(&worktree.path).unwrap();
    assert!(dirty_merged[0].dirty);
    assert!(dirty_merged[0].merged);
    assert_eq!(
        format_list_line(&dirty_merged[0]),
        format!(
            "teammate-a  assignment-one  {}  dirty  merged  {}",
            worktree.branch,
            worktree.path.display()
        )
    );
    write_artifact(
        "delegation_worktrees_list.json",
        &json!({
            "fresh": entries,
            "dirty": dirty,
            "unmerged": unmerged,
            "merged": merged,
            "dirtyMerged": dirty_merged,
            "line": merged_line
        }),
    );
}

#[test]
fn delegation_worktree_cap_is_enforced() {
    let repo = tempfile::tempdir_in(Path::new(env!("CARGO_TARGET_TMPDIR"))).expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(repo.path(), &["commit", "-qm", "initial", "--allow-empty"]);
    std::fs::create_dir_all(repo.path().join(".rushdino")).unwrap();
    std::fs::write(
        repo.path().join(".rushdino/delegation-worktrees.toml"),
        "max_linked_worktrees = 2\n",
    )
    .unwrap();
    let limit = worktree_limit(repo.path()).unwrap();
    let first = claim(repo.path(), "first", limit, "teammate-a").unwrap();
    let second = claim(repo.path(), "second", limit, "teammate-b").unwrap();
    let paths = worktrees(repo.path());
    assert_eq!(paths.len(), 3, "main checkout and two linked worktrees");
    assert!(paths.contains(&first.path));
    assert!(paths.contains(&second.path));
    let branches = git(repo.path(), &["branch", "--list", "delegation/*"]);
    assert_eq!(branches.lines().count(), 2);

    let error = claim(
        repo.path(),
        "third",
        worktree_limit(repo.path()).unwrap(),
        "teammate-c",
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("linked worktree limit"),
        "{error}"
    );
    assert_eq!(
        worktrees(repo.path()),
        paths,
        "no third registered worktree"
    );
    assert_eq!(
        git(repo.path(), &["branch", "--list", "delegation/*"]),
        branches,
        "no third delegation branch"
    );
    assert_eq!(
        std::fs::read_dir(repo.path().join(".rushdino/worktrees"))
            .unwrap()
            .count(),
        2,
        "no third worktree directory"
    );
    write_artifact(
        "delegation_worktrees_cap.json",
        &json!({"worktrees": paths, "branches": branches, "error": error.to_string()}),
    );
}

#[test]
fn gc_removes_only_clean_merged_delegation_worktrees() {
    let repo = tempfile::tempdir_in(Path::new(env!("CARGO_TARGET_TMPDIR"))).expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(repo.path(), &["commit", "-qm", "initial", "--allow-empty"]);

    let merged_wt = create(repo.path(), "merged-assignment", None, "teammate-a").unwrap();
    std::fs::write(merged_wt.path.join("merged.txt"), "merged\n").unwrap();
    finish(repo.path(), &merged_wt.path, "merged work")
        .unwrap()
        .expect("merged commit");
    git(repo.path(), &["merge", "--ff-only", &merged_wt.branch]);

    let dirty_wt = create(repo.path(), "dirty-assignment", None, "teammate-b").unwrap();
    std::fs::write(dirty_wt.path.join("dirty.txt"), "uncommitted\n").unwrap();

    let unmerged_wt = create(repo.path(), "unmerged-assignment", None, "teammate-c").unwrap();
    std::fs::write(unmerged_wt.path.join("unmerged.txt"), "unmerged\n").unwrap();
    finish(repo.path(), &unmerged_wt.path, "unmerged work")
        .unwrap()
        .expect("unmerged commit");

    let fresh_wt = create(repo.path(), "fresh-assignment", None, "teammate-d").unwrap();

    let merged_path = merged_wt.path.clone();
    let merged_branch = merged_wt.branch.clone();
    let dirty_path = dirty_wt.path.clone();
    let dirty_branch = dirty_wt.branch.clone();
    let unmerged_path = unmerged_wt.path.clone();
    let unmerged_branch = unmerged_wt.branch.clone();
    let fresh_path = fresh_wt.path.clone();
    let fresh_branch = fresh_wt.branch.clone();

    drop((merged_wt, dirty_wt, unmerged_wt, fresh_wt));

    let removed = gc(repo.path()).unwrap();
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].assignment_id, "merged-assignment");
    assert_eq!(removed[0].path, merged_path);
    assert!(!merged_path.exists(), "clean merged worktree is removed");
    assert!(dirty_path.exists(), "dirty uncommitted worktree is kept");
    assert!(unmerged_path.exists(), "clean unmerged worktree is kept");
    assert!(fresh_path.exists(), "fresh unused worktree is kept");

    for branch in [
        &merged_branch,
        &dirty_branch,
        &unmerged_branch,
        &fresh_branch,
    ] {
        assert_eq!(
            git(
                repo.path(),
                &["branch", "--format=%(refname:short)", "--list", branch]
            )
            .trim(),
            branch,
            "delegation branch {branch} must never be deleted by gc"
        );
    }
    write_artifact(
        "delegation_worktrees_gc.json",
        &json!({
            "removed": removed,
            "kept": [dirty_path, unmerged_path, fresh_path],
            "branches": [merged_branch, dirty_branch, unmerged_branch, fresh_branch]
        }),
    );
}

#[tokio::test]
async fn parallel_delegations_get_separate_worktrees_and_branches() {
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir_in(Path::new(env!("CARGO_TARGET_TMPDIR"))).expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(repo.path().join("tracked.txt"), "committed\n").unwrap();
    git(repo.path(), &["add", "tracked.txt"]);
    git(repo.path(), &["commit", "-qm", "initial"]);
    let root = repo.path().canonicalize().unwrap();

    let h = ToolHarness::start(home.path(), |_| {}).await;
    for name in ["scout", "scribe"] {
        h.api
            .post(
                "/api/agents",
                json!({
                    "name": name,
                    "description": "writes files",
                    "systemPrompt": format!("You are {name}, a project worker."),
                    "tools": "read, bash",
                    "create": true
                }),
            )
            .await;
    }
    let (project, pm) = h.create_project("parallel-worktrees-test").await;
    h.api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path": &root}),
        )
        .await;
    let calls = [("scout", "first"), ("scribe", "second")]
        .into_iter()
        .map(|(name, marker)| {
            let command = format!("echo {marker} > assignment.txt");
            let task =
                json!({"steps": [[{"tool": "bash", "args": {"command": command}}]]}).to_string();
            ("delegate", json!({"agent_name": name, "task": task}))
        })
        .collect();
    let (_, messages) = h.tools(&pm, calls).await;
    let results: Vec<String> = messages
        .iter()
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect();

    let entries = list(&root).unwrap();
    assert_eq!(
        entries.len(),
        2,
        "two separate delegation worktrees: {results:?}"
    );
    assert_ne!(entries[0].worktree.path, entries[1].worktree.path);
    assert_ne!(entries[0].worktree.branch, entries[1].worktree.branch);
    assert_ne!(
        entries[0].worktree.assignment_id,
        entries[1].worktree.assignment_id
    );

    for entry in &entries {
        let name = entry
            .worktree
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("worktree directory name");
        let id = name
            .strip_prefix("delegation-")
            .expect("delegation-<uuid> directory name");
        assert!(uuid::Uuid::parse_str(id).is_ok(), "expected UUID: {id}");
        assert_eq!(
            entry.worktree.path,
            root.join(".rushdino/worktrees")
                .join(format!("delegation-{id}"))
        );
        assert_eq!(entry.worktree.branch, format!("delegation/{id}"));
        assert_eq!(
            git(&entry.worktree.path, &["branch", "--show-current"]).trim(),
            entry.worktree.branch
        );
        let lease_path = root.join(".git/rushdino-delegations/leases").join(name);
        assert_eq!(
            std::fs::read_to_string(&lease_path).unwrap(),
            entry.worktree.assignment_id
        );
    }

    let mut owners: Vec<_> = entries.iter().map(|e| e.worktree.owner.as_str()).collect();
    owners.sort();
    assert_eq!(owners, ["scout", "scribe"]);

    write_artifact(
        "parallel_delegations_worktrees.json",
        &json!({"entries": entries, "results": results}),
    );
    h.stop().await;
}

#[tokio::test]
async fn project_delegations_keep_separate_worktrees_with_dirty_caller_state() {
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir_in(Path::new(env!("CARGO_TARGET_TMPDIR"))).expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(repo.path().join("tracked.txt"), "committed\n").unwrap();
    git(repo.path(), &["add", "tracked.txt"]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "initial",
        ],
    );
    std::fs::write(repo.path().join("tracked.txt"), "dirty tracked\n").unwrap();
    std::fs::write(repo.path().join("untracked.txt"), "dirty untracked\n").unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    for name in ["scout", "scribe"] {
        h.api.post("/api/agents", json!({"name":name, "description":"writes files", "systemPrompt":format!("You are {name}, a project worker."), "tools":"read, bash", "create":true})).await;
    }
    let (project, pm) = h.create_project("worktree-test").await;
    h.api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path":repo.path().canonicalize().unwrap()}),
        )
        .await;
    let calls = [("scout", "first"), ("scribe", "second")].into_iter().map(|(name, marker)| {
        let command = format!("cat tracked.txt untracked.txt > observed.txt && echo {marker} > assignment.txt && (echo source > '{}' || echo SOURCE_WRITE_DENIED_{marker})", repo.path().join("source-write.txt").display());
        let task = json!({"steps":[[{"tool":"bash", "args":{"command":command}}]]}).to_string();
        ("delegate", json!({"agent_name":name, "task":task}))
    }).collect();
    let (_, messages) = h.tools(&pm, calls).await;
    let results: Vec<String> = messages
        .iter()
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect();
    {
        let requests = h.requests.lock().unwrap();
        for marker in ["first", "second"] {
            assert!(
                requests
                    .iter()
                    .flat_map(|request| request["messages"].as_array().cloned().unwrap_or_default())
                    .any(|message| message["role"] == "tool"
                        && message["content"]
                            .as_str()
                            .is_some_and(|content| content
                                .contains(&format!("SOURCE_WRITE_DENIED_{marker}")))),
                "{marker} must be refused writes to the source checkout"
            );
        }
    }
    assert!(!repo.path().join("source-write.txt").exists());
    let paths = worktrees(repo.path());
    assert_eq!(
        paths.len(),
        3,
        "each assignment must retain a worktree: {paths:?}, {results:?}"
    );
    let assignments: Vec<_> = paths
        .iter()
        .filter(|path| path != &&repo.path().canonicalize().unwrap())
        .collect();
    let mut branches = Vec::new();
    for path in &assignments {
        assert_eq!(
            std::fs::read_to_string(path.join("observed.txt")).unwrap(),
            "dirty tracked\ndirty untracked\n"
        );
        let result = results
            .iter()
            .find(|result| result.contains(&path.display().to_string()))
            .expect("result reports retained worktree");
        let branch = git(path, &["branch", "--show-current"]);
        let branch = branch.trim();
        assert!(!branch.is_empty(), "assignment has a branch");
        assert!(
            result.contains(branch),
            "result must report branch: {result}"
        );
        branches.push(branch.to_owned());
        assert_eq!(git(path, &["show", "HEAD:tracked.txt"]), "committed\n");
        let changed = git(
            path,
            &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
        );
        assert_eq!(
            changed.lines().collect::<Vec<_>>(),
            ["assignment.txt", "observed.txt"],
            "commit must contain only assignment changes"
        );
    }
    assert_ne!(branches[0], branches[1]);
    let mut markers: Vec<_> = assignments
        .iter()
        .map(|path| std::fs::read_to_string(path.join("assignment.txt")).unwrap())
        .collect();
    markers.sort();
    assert_eq!(markers, ["first\n", "second\n"]);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("tracked.txt")).unwrap(),
        "dirty tracked\n"
    );
    assert!(!repo.path().join("assignment.txt").exists());
    assert!(!repo.path().join("observed.txt").exists());
    write_artifact(
        "delegation_worktrees.json",
        &json!({"worktrees":paths, "results":results}),
    );
    h.stop().await;
}

#[tokio::test]
async fn global_and_non_git_project_delegations_keep_the_existing_workspace() {
    let home = tempfile::tempdir().expect("home");
    let folder = tempfile::tempdir().expect("non-Git project folder");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api.post("/api/agents", json!({"name":"scout", "description":"writes files", "systemPrompt":"You are Scout, a project worker.", "tools":"read, bash", "create":true})).await;
    let (project, pm) = h.create_project("non-git-test").await;
    h.api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path":folder.path().canonicalize().unwrap()}),
        )
        .await;
    for (session, marker) in [("desktop", "global"), (pm.as_str(), "project")] {
        let task = json!({"steps":[[{"tool":"bash", "args":{"command":format!("echo {marker} > {marker}.txt")}}]]}).to_string();
        let result = h
            .tool(
                session,
                "delegate",
                json!({"agent_name":"scout", "task":task}),
            )
            .await;
        assert!(!result.starts_with("[tool_error"), "{result}");
        assert_eq!(
            std::fs::read_to_string(
                home.path()
                    .join(if session == "desktop" {
                        "agents/scout/workspace".to_owned()
                    } else {
                        format!("agents/scout/projects/{project}/workspace")
                    })
                    .join(format!("{marker}.txt"))
            )
            .unwrap(),
            format!("{marker}\n")
        );
        assert!(!folder.path().join(format!("{marker}.txt")).exists());
    }
    write_artifact(
        "delegation_worktrees_fallback.json",
        &json!({"global":"workspace", "nonGitProject":"workspace"}),
    );
    h.stop().await;
}

#[tokio::test]
async fn cancelling_a_delegation_keeps_its_written_changes() {
    use std::time::Duration;

    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "initial",
            "--allow-empty",
        ],
    );
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api.post("/api/agents", json!({"name":"scout", "description":"writes files", "systemPrompt":"You are Scout, a project worker.", "tools":"read, bash", "create":true})).await;
    let (project, _) = h.create_project("cancel-test").await;
    h.api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path":repo.path().canonicalize().unwrap()}),
        )
        .await;
    // Only the shell's output spells this marker, so the provider pauses after the write.
    let paused = h.llm.pause_request_containing("cancelmarker");
    let task = json!({"steps":[[{"tool":"bash", "args":{"command":"echo retained > cancellation.txt; printf '\\143\\141\\156\\143\\145\\154\\155\\141\\162\\153\\145\\162'"}}]]}).to_string();
    let message =
        json!({"tool":"delegate", "args":{"agent_name":"scout", "task":task}}).to_string();
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message":message, "conversationId":"desktop", "projectId":project}),
        )
        .await;
    let id = run["id"].as_str().expect("run id");
    tokio::time::timeout(Duration::from_secs(20), paused.wait_for_request())
        .await
        .expect("delegate wrote and reached provider");
    let before = worktrees(repo.path());
    assert_eq!(before.len(), 2, "{before:?}");
    let path = before
        .iter()
        .find(|path| *path != &repo.path().canonicalize().unwrap())
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(path.join("cancellation.txt")).unwrap(),
        "retained\n"
    );
    h.api
        .post(&format!("/api/runs/{id}/abort"), json!({}))
        .await;
    paused.release();
    let waited = h
        .api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(waited["state"], "aborted", "{waited}");
    assert_eq!(
        std::fs::read_to_string(path.join("cancellation.txt")).unwrap(),
        "retained\n"
    );
    assert!(worktrees(repo.path()).contains(path));
    write_artifact(
        "delegation_worktrees_cancel.json",
        &json!({"state":waited["state"], "worktree":path}),
    );
    h.stop().await;
}

#[tokio::test]
async fn editing_a_preexisting_dirty_file_preserves_the_work_without_committing_it() {
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(repo.path().join("shared.txt"), "committed\n").unwrap();
    git(repo.path(), &["add", "shared.txt"]);
    git(repo.path(), &["commit", "-qm", "initial"]);
    let original_head = git(repo.path(), &["rev-parse", "HEAD"]);
    std::fs::write(repo.path().join("shared.txt"), "caller change\n").unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api.post("/api/agents", json!({"name":"scout", "description":"writes files", "systemPrompt":"You are Scout, a project worker.", "tools":"read, bash", "create":true})).await;
    let (project, pm) = h.create_project("conflict-test").await;
    h.api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path":repo.path().canonicalize().unwrap()}),
        )
        .await;
    let task =
        json!({"steps":[[{"tool":"bash", "args":{"command":"echo agent-change >> shared.txt"}}]]})
            .to_string();
    let result = h
        .tool(&pm, "delegate", json!({"agent_name":"scout", "task":task}))
        .await;
    let paths = worktrees(repo.path());
    assert_eq!(paths.len(), 2, "{paths:?}; {result}");
    let path = paths
        .iter()
        .find(|path| *path != &repo.path().canonicalize().unwrap())
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(path.join("shared.txt")).unwrap(),
        "caller change\nagent-change\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("shared.txt")).unwrap(),
        "caller change\n"
    );
    assert_eq!(
        git(path, &["rev-parse", "HEAD"]),
        original_head,
        "must not commit mixed changes"
    );
    assert!(
        result.contains(&path.display().to_string()),
        "must report preserved worktree: {result}"
    );
    assert!(
        result.to_lowercase().contains("dirty") || result.to_lowercase().contains("conflict"),
        "must report why no commit was made: {result}"
    );
    write_artifact(
        "delegation_worktrees_conflict.json",
        &json!({"result":result, "worktree":path}),
    );
    h.stop().await;
}

#[tokio::test]
async fn management_routes_enforce_operator_scope_and_safe_removal() {
    use reqwest::{Method, StatusCode};
    use rushdino_agent::caller::Caller;
    use std::time::Duration;

    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repository");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["config", "user.name", "Test"]);
    git(
        repo.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(repo.path(), &["commit", "-qm", "initial", "--allow-empty"]);
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api.post("/api/agents", json!({"name":"scout", "description":"writes files", "systemPrompt":"You are Scout management fixture.", "tools":"read, bash", "create":true})).await;
    let (project, _) = h.create_project("management-test").await;
    let (other_project, _) = h.create_project("other-project").await;
    let folder = h
        .api
        .post(
            &format!("/api/projects/{project}/folders"),
            json!({"path":repo.path().canonicalize().unwrap()}),
        )
        .await;
    let folder = folder["id"].as_str().expect("folder id");
    let list = format!("/api/projects/{project}/folders/{folder}/delegation-worktrees");
    let other_list = format!("/api/projects/{other_project}/folders/{folder}/delegation-worktrees");
    let paused = h
        .llm
        .pause_request_containing("You are Scout management fixture.");
    let task = "Inspect the repository without changing files.";
    let message =
        json!({"tool":"delegate", "args":{"agent_name":"scout", "task":task}}).to_string();
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message":message, "conversationId":"desktop", "projectId":project}),
        )
        .await;
    let run_id = run["id"].as_str().expect("run id");
    tokio::time::timeout(Duration::from_secs(20), paused.wait_for_request())
        .await
        .expect("active delegate reached provider");
    let listed = h.api.get(&list).await;
    let items = listed["items"].as_array().expect("worktree list");
    assert_eq!(items.len(), 1, "{listed}");
    assert_eq!(items[0]["active"], true, "{listed}");
    let assignment = items[0]["worktree"]["assignment_id"]
        .as_str()
        .expect("assignment id");
    let path = PathBuf::from(
        items[0]["worktree"]["path"]
            .as_str()
            .expect("worktree path"),
    );
    assert!(path.is_dir());
    let remove = format!("{list}/{assignment}");
    let (status, _) = h.api.call(Method::GET, &other_list, None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "folder belongs to another Project"
    );
    let (status, _) = h
        .api
        .call(Method::DELETE, &format!("{other_list}/{assignment}"), None)
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "cannot remove through another Project"
    );
    let token = crate::support::caller_token(
        &h.state,
        Caller {
            actor: "scout".into(),
            project: Some(project.clone()),
            ..Default::default()
        },
    );
    for (method, route) in [
        (Method::GET, list.as_str()),
        (Method::DELETE, remove.as_str()),
    ] {
        let (status, body) = h
            .api
            .call_as(token.secret(), method.clone(), route, json!({}))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {body}");
        let (status, body) = h
            .api
            .call_as("invalid-token", method.clone(), route, json!({}))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {body}");
    }
    let (status, body) = h.api.call(Method::DELETE, &remove, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "active worktree: {body}");
    assert!(path.is_dir());
    paused.release();
    let done = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    std::fs::write(path.join("extra.txt"), "keep me\n").unwrap();
    let (status, body) = h.api.call(Method::DELETE, &remove, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "dirty worktree: {body}");
    assert_eq!(
        std::fs::read_to_string(path.join("extra.txt")).unwrap(),
        "keep me\n"
    );
    std::fs::remove_file(path.join("extra.txt")).unwrap();
    let (status, removed) = h.api.call(Method::DELETE, &remove, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "clean completed worktree: {removed}"
    );
    assert_eq!(removed["assignment_id"], assignment);
    assert_eq!(removed["removed"], true);
    assert!(!path.exists());
    assert!(h.api.get(&list).await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    write_artifact(
        "delegation_worktrees_management.json",
        &json!({"wrongProject":404,"agent":403,"invalidToken":401,"active":409,"dirty":409,"removed":removed}),
    );
    h.stop().await;
}
