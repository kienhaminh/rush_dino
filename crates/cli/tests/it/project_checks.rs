//! `rushdino project checks` lists how to verify code in any folder, with no server running.
//! Writes the outputs to `$CARGO_TARGET_TMPDIR/project_checks.json`.
//!
//! Failure modes this guards:
//! - the command needs a running server or a Project;
//! - `--dir` or the current folder is ignored;
//! - the JSON loses fast-first order, the working folder or where a check came from;
//! - repository instructions do not win over detected manifests;
//! - a folder with nothing to check, or a missing one, is not reported plainly.
use std::{path::Path, process::Command};

use serde_json::{json, Value};

fn rushdino(home: &Path, cwd: &Path, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", home)
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("run rushdino");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[test]
fn project_checks_lists_verification_commands_for_any_folder() {
    // A home with no config: nothing is running and no Project exists.
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let root = repo.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    write(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\n",
    );
    write(&root, "crates/app/src/lib.rs", "");
    write(
        &root,
        "web/package.json",
        r#"{"scripts": {"test": "vitest run", "typecheck": "tsc -b"}}"#,
    );
    write(&root, "web/bun.lock", "");

    let (ok, stdout, stderr) = rushdino(
        home.path(),
        &root,
        &["project", "checks", "--dir", "crates/app/src", "--json"],
    );
    assert!(ok, "{stderr}");
    let rust: Value = serde_json::from_str(&stdout).expect("JSON");
    assert_eq!(rust["origin"], "detected");
    assert_eq!(rust["root"], json!(root.join("crates/app")));
    let commands: Vec<(&str, &str)> = rust["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["command"].as_str().unwrap(), c["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        commands,
        [
            ("cargo fmt --all -- --check", "fast"),
            ("cargo check --workspace --all-targets", "fast"),
            (
                "cargo clippy --workspace --all-targets -- -D warnings",
                "fast"
            ),
            ("cargo test -p app", "fast"),
            ("cargo test --workspace", "full"),
        ]
    );
    assert_eq!(rust["checks"][0]["cwd"], json!(root));
    assert_eq!(rust["checks"][0]["source"], "Cargo.toml");

    // Without --dir the current folder counts; the human view names kind and folder.
    let (ok, web_text, stderr) = rushdino(home.path(), &root.join("web"), &["project", "checks"]);
    assert!(ok, "{stderr}");
    assert!(web_text.contains("fast  bun run typecheck"), "{web_text}");
    assert!(web_text.contains("full  bun run test"), "{web_text}");

    // Repository instructions win over the manifests.
    write(
        &root,
        "AGENTS.md",
        "# Rules\n\n## Verification\n\n```sh\njust verify-fast\ncargo test --workspace\n```\n",
    );
    let (ok, stdout, stderr) = rushdino(
        home.path(),
        &root,
        &["project", "checks", "--dir", "crates/app", "--json"],
    );
    assert!(ok, "{stderr}");
    let preferred: Value = serde_json::from_str(&stdout).expect("JSON");
    assert_eq!(preferred["origin"], "instructions");
    let listed: Vec<&str> = preferred["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["command"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["just verify-fast", "cargo test --workspace"]);
    assert_eq!(preferred["checks"][0]["source"], "AGENTS.md");

    // Nothing to check, and a missing folder.
    let bare = tempfile::tempdir().expect("bare");
    std::fs::create_dir(bare.path().join(".git")).unwrap();
    write(bare.path(), "notes.md", "# Notes\n");
    let (ok, empty, stderr) = rushdino(home.path(), bare.path(), &["project", "checks"]);
    assert!(ok, "{stderr}");
    assert!(empty.contains("No checks found"), "{empty}");
    let (ok, _, missing) = rushdino(home.path(), &root, &["project", "checks", "--dir", "nope"]);
    assert!(!ok);
    assert!(missing.contains("is not a folder"), "{missing}");

    let evidence = json!({
        "rust": rust,
        "web": web_text,
        "instructions": preferred,
        "empty": empty,
        "missing": missing,
    });
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("project_checks.json"),
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .expect("write evidence");
}
