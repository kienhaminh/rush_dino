use std::path::Path;
use std::process::Command;

use serde_json::json;

use super::*;

fn context(actor: &str, conversation: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        conversation_id: Some(conversation.to_owned()),
        ..Default::default()
    }
}

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

/// A repository with root and nested instruction files, and a runtime home outside it.
fn fixture() -> (
    tempfile::TempDir,
    PathBuf,
    tempfile::TempDir,
    RepoContextNotes,
) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap().join("app");
    std::fs::create_dir_all(repo.join("web/src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "# app\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "init",
        ],
    );
    std::fs::write(
        repo.join("AGENTS.md"),
        "Run `make check` before finishing.\n",
    )
    .unwrap();
    std::fs::write(repo.join("web/AGENTS.md"), "Use pnpm, never npm.\n").unwrap();
    std::fs::write(repo.join("web/src/app.ts"), "export {};\n").unwrap();
    let home = tempfile::tempdir().unwrap();
    let notes = RepoContextNotes::new();
    notes.set_runtime_home(home.path().to_path_buf());
    (dir, repo, home, notes)
}

#[test]
fn a_leading_cd_names_the_folder_a_command_works_in() {
    assert_eq!(
        leading_cd("cd /src/app && cargo test").as_deref(),
        Some("/src/app")
    );
    assert_eq!(leading_cd("  cd '/my app'; ls").as_deref(), Some("/my app"));
    assert_eq!(
        leading_cd("cd \"/my app\" && ls").as_deref(),
        Some("/my app")
    );
    assert_eq!(leading_cd("cd /src/app\nls").as_deref(), Some("/src/app"));
    assert_eq!(leading_cd("cd /src/app"), None);
    assert_eq!(leading_cd("cd /src/app | cat"), None);
    assert_eq!(leading_cd("echo cd /src && ls"), None);
}

#[test]
fn instruction_files_run_from_the_root_down_to_the_folder() {
    let (_dir, repo, _home, _notes) = fixture();
    let files = instruction_files(&repo, &repo.join("web/src"));
    assert_eq!(
        files,
        vec![repo.join("AGENTS.md"), repo.join("web/AGENTS.md")]
    );
    assert!(instruction_files(&repo, Path::new("/elsewhere")).is_empty());
}

#[cfg(unix)]
#[test]
fn a_claude_md_linked_to_agents_md_is_named_once() {
    let (_dir, repo, _home, _notes) = fixture();
    std::os::unix::fs::symlink("AGENTS.md", repo.join("CLAUDE.md")).unwrap();
    let files = instruction_files(&repo, &repo);
    assert_eq!(files, vec![repo.join("AGENTS.md")]);
}

#[test]
fn a_repository_holding_the_runtime_home_is_not_described() {
    let (_dir, repo, _home, _notes) = fixture();
    let inside = repo.join(".rushdino");
    std::fs::create_dir_all(&inside).unwrap();
    assert_eq!(find_repo(&repo.join("README.md"), &inside), None);
    assert_eq!(
        find_repo(&repo.join("web/src/app.ts"), Path::new("/nowhere")),
        Some(repo.clone())
    );
    assert_eq!(find_repo(Path::new("/"), Path::new("/nowhere")), None);
}

#[tokio::test]
async fn the_first_call_in_a_repository_carries_its_status_and_instructions_once() {
    let (_dir, repo, _home, notes) = fixture();
    let ctx = context("main", "chat-1");
    let readme = json!({ "path": repo.join("README.md").display().to_string() });

    let note = notes
        .note("read", &readme, &ctx)
        .await
        .expect("a first note");
    assert!(
        note.contains(&format!("[repository context: {}]", repo.display())),
        "{note}"
    );
    assert!(note.contains("## main"), "{note}");
    assert!(note.contains("?? "), "{note}");
    assert!(
        note.contains("--- AGENTS.md ---\nRun `make check` before finishing."),
        "{note}"
    );
    assert!(!note.contains("pnpm"), "{note}");

    assert_eq!(notes.note("read", &readme, &ctx).await, None);

    let nested = json!({ "command": format!("cd {} && pnpm test", repo.join("web").display()) });
    let note = notes
        .note("bash", &nested, &ctx)
        .await
        .expect("the nested file");
    assert!(
        note.contains("--- web/AGENTS.md ---\nUse pnpm, never npm."),
        "{note}"
    );
    assert!(!note.contains("git status"), "{note}");
    assert!(!note.contains("make check"), "{note}");

    // Another bot, or the same bot in another chat, is told again.
    assert!(notes
        .note("read", &readme, &context("reviewer", "chat-1"))
        .await
        .is_some());
    assert!(notes
        .note("read", &readme, &context("main", "chat-2"))
        .await
        .is_some());
}

#[tokio::test]
async fn calls_outside_a_repository_or_without_a_path_carry_nothing() {
    let (dir, repo, _home, notes) = fixture();
    let ctx = context("main", "chat-1");
    let outside = dir.path().join("notes.txt");
    std::fs::write(&outside, "x").unwrap();
    let args = json!({ "path": outside.display().to_string() });
    assert_eq!(notes.note("read", &args, &ctx).await, None);
    assert_eq!(
        notes
            .note("glob", &json!({ "pattern": "*.rs" }), &ctx)
            .await,
        None
    );
    assert_eq!(
        notes.note("bash", &json!({ "command": "ls" }), &ctx).await,
        None
    );
    let relative = json!({ "path": "README.md" });
    assert_eq!(notes.note("read", &relative, &ctx).await, None);
    let elsewhere = json!({ "path": repo.join("README.md").display().to_string() });
    assert_eq!(notes.note("send_user", &elsewhere, &ctx).await, None);

    // A turn working in the repository resolves relative paths and defaults there.
    let pinned = ToolExecutionContext {
        workspace_override: Some(repo.join("web")),
        ..context("main", "chat-3")
    };
    let note = notes
        .note("grep", &json!({ "pattern": "x" }), &pinned)
        .await
        .unwrap();
    assert!(note.contains("--- web/AGENTS.md ---"), "{note}");
}

#[tokio::test]
async fn a_note_needs_a_runtime_home() {
    let (_dir, repo, _home, _notes) = fixture();
    let notes = RepoContextNotes::new();
    let args = json!({ "path": repo.join("README.md").display().to_string() });
    assert_eq!(
        notes.note("read", &args, &context("main", "chat-1")).await,
        None
    );
}

#[test]
fn a_long_instruction_file_is_cut_with_a_pointer() {
    let (_dir, repo, _home, _notes) = fixture();
    let long = "x".repeat(MAX_FILE_CHARS + 50);
    std::fs::write(repo.join("AGENTS.md"), &long).unwrap();
    let note = render(&repo, false, None, &[repo.join("AGENTS.md")]).unwrap();
    assert!(note.contains("[… 50 more characters; read "), "{note}");
    assert_eq!(render(&repo, false, None, &[]), None);
}
