//! `rushdino repo map|symbol|status|diff` give repository context for any folder with no
//! server running. Writes the outputs to `$CARGO_TARGET_TMPDIR/repo_context.json`.
//!
//! Failure modes this guards:
//! - a command needs a running server or a Project;
//! - `--dir` or the current folder is ignored;
//! - ignored files, build output or dependencies reach the map or the references;
//! - the budget is not honored, or the map hides that it left files out;
//! - a definition is reported as a reference, or a reference is missed;
//! - status misreads the branch, staged, unstaged or untracked files or recent commits;
//! - a diff of one path or of staged changes shows the wrong changes;
//! - a folder outside a repository or a bad symbol name fails without a plain reason.
use std::{path::Path, process::Command};

use serde_json::{Value, json};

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

fn json_of(home: &Path, cwd: &Path, args: &[&str]) -> Value {
    let (ok, stdout, stderr) = rushdino(home, cwd, args);
    assert!(ok, "{args:?}: {stderr}");
    serde_json::from_str(&stdout).unwrap_or_else(|error| panic!("{args:?}: {error}: {stdout}"))
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ada")
        .env("GIT_AUTHOR_EMAIL", "ada@example.com")
        .env("GIT_COMMITTER_NAME", "Ada")
        .env("GIT_COMMITTER_EMAIL", "ada@example.com")
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn paths(values: &Value) -> Vec<String> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value["path"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn repo_commands_map_find_and_report_git_state_without_a_server() {
    // A home with no config: nothing is running and no Project exists.
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let root = repo.path().canonicalize().unwrap();
    write(&root, ".gitignore", "generated/\n*.log\n");
    write(
        &root,
        "src/main.rs",
        "mod billing;\n\nfn main() {\n    billing::charge(3);\n}\n",
    );
    write(
        &root,
        "src/billing.rs",
        "pub struct Invoice {\n    pub total: u64,\n}\n\nimpl Invoice {\n    pub fn charge(&self) {}\n}\n\npub fn charge(total: u64) -> Invoice {\n    Invoice { total }\n}\n",
    );
    write(
        &root,
        "web/src/checkout.ts",
        "export function startCheckout(total: number) {\n  return charge(total);\n}\n",
    );
    write(&root, "tools/report.py", "def charge_report():\n    pass\n");
    write(&root, "generated/billing.rs", "pub fn charge() {}\n");
    write(&root, "target/debug/build.rs", "pub fn charge() {}\n");
    write(
        &root,
        "web/node_modules/lib/index.js",
        "function charge() {}\n",
    );
    write(&root, "server.log", "charge failed\n");
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "add billing"]);
    git(&root, &["checkout", "-q", "-b", "feature/refunds"]);

    // Map: only real sources, symbols with lines, the query's file first.
    let map = json_of(
        home.path(),
        &root,
        &["repo", "map", "--query", "invoice", "--json"],
    );
    assert_eq!(map["git"], true);
    assert_eq!(map["root"], json!(root));
    let mapped = paths(&map["files"]);
    assert_eq!(mapped[0], "src/billing.rs");
    let mut sorted = mapped.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            ".gitignore",
            "src/billing.rs",
            "src/main.rs",
            "tools/report.py",
            "web/src/checkout.ts"
        ]
    );
    let billing: Vec<(u64, &str, &str)> = map["files"][0]["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["line"].as_u64().unwrap(),
                s["kind"].as_str().unwrap(),
                s["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        billing,
        [
            (1, "struct", "Invoice"),
            (5, "impl", "Invoice"),
            (6, "method", "charge"),
            (9, "function", "charge")
        ]
    );
    let (ok, map_text, stderr) = rushdino(home.path(), &root.join("web"), &["repo", "map"]);
    assert!(ok, "{stderr}");
    assert!(
        map_text.contains("src/checkout.ts\n  1: export function startCheckout(total: number)\n"),
        "{map_text}"
    );
    assert!(!map_text.contains("billing.rs"), "{map_text}");

    // A small budget leaves files out and says so.
    for i in 0..40 {
        write(
            &root,
            &format!("src/gen/module_{i:02}.rs"),
            &format!("pub fn handler_{i}() {{}}\npub fn helper_{i}() {{}}\n"),
        );
    }
    let small = json_of(
        home.path(),
        &root,
        &["repo", "map", "--budget", "200", "--json"],
    );
    assert_eq!(small["budget"], 200);
    assert!(small["used"].as_u64().unwrap() <= 200);
    assert!(small["filesOmitted"].as_u64().unwrap() > 0);
    let (ok, small_text, _) = rushdino(home.path(), &root, &["repo", "map", "--budget", "200"]);
    assert!(ok);
    assert!(small_text.contains("more files not shown"), "{small_text}");

    // Symbol: definitions apart from references; ignored and generated files never count.
    let symbol = json_of(
        home.path(),
        &root,
        &["repo", "symbol", "charge", "--refs", "--json"],
    );
    let definitions: Vec<(String, u64)> = symbol["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["path"].as_str().unwrap().to_owned(),
                d["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        definitions,
        [
            ("src/billing.rs".to_owned(), 6),
            ("src/billing.rs".to_owned(), 9)
        ]
    );
    let references: Vec<(String, u64)> = symbol["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["path"].as_str().unwrap().to_owned(),
                d["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        references,
        [
            ("src/main.rs".to_owned(), 4),
            ("web/src/checkout.ts".to_owned(), 2)
        ]
    );
    assert_eq!(symbol["references"][0]["text"], "billing::charge(3);");
    let (ok, symbol_text, _) = rushdino(home.path(), &root, &["repo", "symbol", "Invoice::charge"]);
    assert!(ok);
    assert!(
        symbol_text.contains("src/billing.rs:6  method  pub fn charge(&self)"),
        "{symbol_text}"
    );
    assert!(!symbol_text.contains("billing.rs:9"), "{symbol_text}");
    let (ok, _, bad_name) = rushdino(home.path(), &root, &["repo", "symbol", "two words"]);
    assert!(!ok);
    assert!(bad_name.contains("is not a symbol name"), "{bad_name}");

    // Status: branch, staged, unstaged, untracked and the commit, from a subfolder.
    std::fs::remove_dir_all(root.join("src/gen")).unwrap();
    write(
        &root,
        "src/billing.rs",
        "pub struct Invoice {\n    pub total: u64,\n    pub refunded: bool,\n}\n\nimpl Invoice {\n    pub fn charge(&self) {}\n}\n\npub fn charge(total: u64) -> Invoice {\n    Invoice { total, refunded: false }\n}\n",
    );
    write(
        &root,
        "tools/report.py",
        "def charge_report():\n    return 1\n",
    );
    git(&root, &["add", "tools/report.py"]);
    write(&root, "src/refund.rs", "pub fn refund() {}\n");
    let status = json_of(
        home.path(),
        &root.join("src"),
        &["repo", "status", "--json"],
    );
    assert_eq!(status["root"], json!(root));
    assert_eq!(status["branch"], "feature/refunds");
    assert_eq!(status["upstream"], Value::Null);
    assert_eq!(paths(&status["staged"]["files"]), ["tools/report.py"]);
    assert_eq!(paths(&status["unstaged"]["files"]), ["src/billing.rs"]);
    assert_eq!(paths(&status["untracked"]["files"]), ["src/refund.rs"]);
    assert_eq!(status["unstagedStat"]["insertions"], 2);
    assert_eq!(status["unstagedStat"]["deletions"], 1);
    assert_eq!(status["recentCommits"][0]["subject"], "add billing");
    let (ok, status_text, _) = rushdino(home.path(), &root, &["repo", "status"]);
    assert!(ok);
    assert!(
        status_text.contains("On branch feature/refunds"),
        "{status_text}"
    );
    assert!(
        status_text.contains("modified   src/billing.rs"),
        "{status_text}"
    );
    assert!(
        status_text.contains("untracked  src/refund.rs"),
        "{status_text}"
    );

    // Diff: one path relative to --dir, staged changes, an untracked file.
    let diff = json_of(
        home.path(),
        &root,
        &["repo", "diff", "billing.rs", "--dir", "src", "--json"],
    );
    let diff_text = diff["text"].as_str().unwrap();
    assert!(
        diff_text.contains("+    pub refunded: bool,"),
        "{diff_text}"
    );
    assert_eq!(diff["truncated"], false);
    let (ok, staged, _) = rushdino(home.path(), &root, &["repo", "diff", "--staged"]);
    assert!(ok);
    assert!(
        staged.contains("+    return 1") && !staged.contains("refunded"),
        "{staged}"
    );
    let (ok, untracked, _) = rushdino(home.path(), &root, &["repo", "diff", "src/refund.rs"]);
    assert!(ok);
    assert!(untracked.contains("+pub fn refund() {}"), "{untracked}");

    // Outside a repository: the map walks the folder; status says why it cannot answer.
    let plain = tempfile::tempdir().expect("plain");
    write(
        plain.path(),
        "lib.py",
        "class Store:\n    def load(self):\n        pass\n",
    );
    let plain_map = json_of(home.path(), plain.path(), &["repo", "map", "--json"]);
    assert_eq!(plain_map["git"], false);
    assert_eq!(plain_map["files"][0]["symbols"][1]["name"], "load");
    let (ok, _, not_repo) = rushdino(home.path(), plain.path(), &["repo", "status"]);
    assert!(!ok);
    assert!(
        not_repo.contains("not inside a git repository"),
        "{not_repo}"
    );

    let evidence = json!({
        "map": map,
        "mapText": map_text,
        "smallMapText": small_text,
        "symbol": symbol,
        "symbolText": symbol_text,
        "status": status,
        "statusText": status_text,
        "diff": diff,
        "staged": staged,
        "untracked": untracked,
        "plainMap": plain_map,
        "notRepo": not_repo,
        "badName": bad_name,
    });
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("repo_context.json"),
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .expect("write evidence");
}
