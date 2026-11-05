//! CLI transport checks for Spec decisions and Library operations against the real server.
use crate::support::{
    self, Evidence, Http, cli, free_port, head_commit, start_server, write_evidence, write_home,
};
use serde_json::{Value, json};
use std::path::Path;

const SECRET: &str = "spec-library-operator-test-secret";
const SPEC: &str = "# Login\n\n## Goal\nSign in.\n\n## Scope\nPasswords.\n\n## Acceptance criteria\n- AC-1: Sessions expire.\n";

async fn run(home: &Path, evidence: &mut Evidence, case: &str, args: &[&str]) -> support::Cli {
    let out = cli(home, args).await;
    evidence.cli(case, args, &out);
    out
}

fn json_output(out: &support::Cli) -> Value {
    assert_eq!(out.code, 0, "stdout: {} stderr: {}", out.stdout, out.stderr);
    serde_json::from_str(&out.stdout).expect("JSON output")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn spec_decisions_and_library_cross_the_cli_boundary() {
    let mut ev = Evidence::default();
    let home = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let folder = files.path().join("docs");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("guide & plan.md"), "Document body\n").unwrap();
    let source = files.path().join("report & notes.pdf");
    std::fs::write(&source, "original bytes").unwrap();
    let text = files.path().join("extracted.txt");
    std::fs::write(&text, "Extracted content\n").unwrap();
    let draft = files.path().join("draft.md");
    std::fs::write(&draft, SPEC).unwrap();
    let port = free_port();
    let config = write_home(home.path(), port, SECRET, None);
    let _server = start_server(home.path(), config).await;
    let http = Http::new(port, Some(SECRET));
    let (status, project) = http
        .post(
            "/api/projects",
            &json!({"name":"Spec Library", "path":folder}),
        )
        .await;
    assert!(status == 200 || status == 201, "{project}");
    let id = project["id"].as_str().unwrap();

    let out = run(
        home.path(),
        &mut ev,
        "draft",
        &[
            "project",
            "spec",
            "draft",
            "--project",
            id,
            "login",
            "--title",
            "Login",
            "--file",
            draft.to_str().unwrap(),
            "--json",
        ],
    )
    .await;
    assert_eq!(json_output(&out)["revision"]["state"], "draft");
    let out = run(
        home.path(),
        &mut ev,
        "submit",
        &[
            "project",
            "spec",
            "submit",
            "--project",
            id,
            "login",
            "--json",
        ],
    )
    .await;
    let submitted = json_output(&out);
    assert_eq!(submitted["revision"]["state"], "submitted");
    let rev = submitted["revision"]["id"].as_str().unwrap();
    let out = run(
        home.path(),
        &mut ev,
        "reject_without_note",
        &[
            "project",
            "spec",
            "decision",
            "--project",
            id,
            "login",
            rev,
            "reject",
            "--json",
        ],
    )
    .await;
    assert_ne!(out.code, 0, "rejection without a reason was accepted");
    assert!(
        out.stderr.contains("note") || out.stderr.contains("reason"),
        "{}",
        out.stderr
    );
    let out = run(
        home.path(),
        &mut ev,
        "approve",
        &[
            "project",
            "spec",
            "decision",
            "--project",
            id,
            "login",
            rev,
            "approve",
            "--json",
        ],
    )
    .await;
    assert_eq!(json_output(&out)["revision"]["state"], "approved");
    let out = run(
        home.path(),
        &mut ev,
        "retire",
        &[
            "project",
            "spec",
            "retire",
            "--project",
            id,
            "login",
            "--json",
        ],
    )
    .await;
    assert!(!json_output(&out)["retiredAt"].is_null());
    let out = run(
        home.path(),
        &mut ev,
        "reinstate",
        &[
            "project",
            "spec",
            "reinstate",
            "--project",
            id,
            "login",
            "--json",
        ],
    )
    .await;
    assert!(json_output(&out)["retiredAt"].is_null());

    let out = run(
        home.path(),
        &mut ev,
        "documents",
        &["project", "library", "documents", "--project", id, "--json"],
    )
    .await;
    let docs = json_output(&out);
    let item = docs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["path"] == "guide & plan.md")
        .expect("document listed");
    let root = item["root"].as_str().unwrap();
    let out = run(
        home.path(),
        &mut ev,
        "read",
        &[
            "project",
            "library",
            "read",
            "--project",
            id,
            "--root",
            root,
            "guide & plan.md",
            "--json",
        ],
    )
    .await;
    assert_eq!(json_output(&out)["text"], "Document body\n");
    let out = run(
        home.path(),
        &mut ev,
        "upload",
        &[
            "project",
            "library",
            "upload",
            "--project",
            id,
            "--path",
            source.to_str().unwrap(),
            "--text-file",
            text.to_str().unwrap(),
            "--json",
        ],
    )
    .await;
    assert_eq!(json_output(&out)["upload"]["name"], "report & notes.pdf");
    let out = run(
        home.path(),
        &mut ev,
        "uploads",
        &["project", "library", "uploads", "--project", id, "--json"],
    )
    .await;
    assert!(
        json_output(&out)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "report & notes.pdf")
    );
    let out = run(
        home.path(),
        &mut ev,
        "upload_text",
        &[
            "project",
            "library",
            "upload-text",
            "--project",
            id,
            "report & notes.pdf",
            "--json",
        ],
    )
    .await;
    assert_eq!(json_output(&out)["text"], "Extracted content\n");
    let out = run(
        home.path(),
        &mut ev,
        "traversal",
        &[
            "project",
            "library",
            "read",
            "--project",
            id,
            "--root",
            root,
            "../extracted.txt",
            "--json",
        ],
    )
    .await;
    assert_ne!(out.code, 0, "traversal accepted: {}", out.stdout);
    let out = run(
        home.path(),
        &mut ev,
        "marks",
        &["project", "library", "marks", "--project", id, "--json"],
    )
    .await;
    assert!(json_output(&out)["marks"].is_array());

    let wrong = tempfile::tempdir().unwrap();
    write_home(wrong.path(), port, "wrong-operator-secret", None);
    let out = run(
        wrong.path(),
        &mut ev,
        "unauthorized",
        &[
            "project",
            "spec",
            "retire",
            "--project",
            id,
            "login",
            "--json",
        ],
    )
    .await;
    assert_ne!(out.code, 0, "incorrect credential accepted");
    assert!(out.stderr.contains("401"), "{}", out.stderr);
    let (status, state) = http.get(&format!("/api/projects/{id}/specs/login")).await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["slug"], "login", "{state}");
    assert_eq!(state.get("retiredAt"), Some(&Value::Null), "{state}");

    let dir = write_evidence(
        "project_library_spec",
        &json!({"test":"project_library_spec", "commit":head_commit()}),
        &ev.events,
        "cargo test -p rushdino-cli --test it project_library_spec::\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}
