//! Project folders through the catalog: the real `rushdino` CLI, which agents
//! run from their shell, links, lists and unlinks folders. Production server,
//! real migrations and HMAC auth.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/project_folders/`.
//!
//! Failure modes this guards:
//! - `catalog list` shows no project command, so an agent cannot find a way to
//!   link a folder;
//! - a link is reported but not persisted, or a second link of the same
//!   path creates a duplicate;
//! - a relative, missing or file path is linked;
//! - unlinking deletes the folder's files, or leaves them in the Library;
//! - the shell form of unlink runs without the user's OK.
use crate::support;

use serde_json::{json, Value};
use support::{
    assert_error, cli, free_port, head_commit, start_server, write_evidence, write_home, Evidence,
    Http,
};

const SECRET: &str = "canary-operator-secret-project-folders-3c9e";

fn paths(listing: &Value) -> Vec<String> {
    let items = if listing["data"].is_object() {
        &listing["data"]["items"]
    } else {
        &listing["items"]
    };
    items
        .as_array()
        .unwrap_or_else(|| panic!("items in {listing}"))
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .collect()
}

async fn create_project(http: &Http, name: &str) -> String {
    let (status, project) = http.post("/api/projects", &json!({"name": name})).await;
    assert!(status == 200 || status == 201, "{project}");
    project["id"].as_str().expect("project id").to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_link_and_unlink_through_the_catalog_from_the_cli() {
    let mut evidence = Evidence::default();
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let folders = tempfile::tempdir().expect("folders");
    let site = folders.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("README.md"), "# Site\nlaunch checklist\n").unwrap();
    let docs = folders.path().join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    let site_path = site.display().to_string();
    let docs_path = docs.display().to_string();

    let port = free_port();
    let config = write_home(home, port, true, SECRET, None);
    let _server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let website = create_project(&http, "Website").await;
    create_project(&http, "Other").await;

    // P01: the discovery that failed before finds the folder commands.
    let args = ["catalog", "list", "--json"];
    let scopes = cli(home, &args).await;
    evidence.cli("P01.scopes", &args, &scopes);
    let scopes = scopes.envelope();
    let project_scope = scopes["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "project")
        .unwrap_or_else(|| panic!("project scope in {scopes}"));
    assert_eq!(project_scope["availability"], "available", "{scopes}");
    let args = ["catalog", "list", "--scope", "project", "--json"];
    let listed = cli(home, &args).await;
    evidence.cli("P01.commands", &args, &listed);
    let listed = listed.envelope();
    let ids = support::ids(&listed["data"]["items"]);
    for id in [
        "project.list",
        "project.get",
        "project.folder.list",
        "project.folder.link",
        "project.folder.unlink",
    ] {
        assert!(ids.iter().any(|i| i == id), "{id} in {listed}");
    }
    let args = [
        "catalog",
        "describe",
        "--command-id",
        "project.folder.link",
        "--json",
    ];
    let described = cli(home, &args).await;
    evidence.cli("P01.describe", &args, &described);
    let described = described.envelope();
    assert_eq!(described["status"], "succeeded", "{described}");

    // P02: the CLI finds the project and links a folder.
    let args = ["project", "list", "--json"];
    let projects = cli(home, &args).await;
    evidence.cli("P02.list", &args, &projects);
    let projects = projects.envelope();
    let found: Vec<&Value> = projects["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    assert!(
        found
            .iter()
            .any(|p| p["projectId"] == website.as_str() && p["name"] == "Website"),
        "{projects}"
    );
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        &website,
        "--path",
        &site_path,
        "--json",
    ];
    let linked = cli(home, &args).await;
    evidence.cli("P02.link", &args, &linked);
    let linked = linked.envelope();
    assert_eq!(linked["status"], "succeeded", "{linked}");
    assert_eq!(linked["data"]["created"], true, "{linked}");
    let site_folder = linked["data"]["folder"]["folderId"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, http_folders) = http.get(&format!("/api/projects/{website}/folders")).await;
    assert_eq!(paths(&http_folders), [site_path.as_str()], "{http_folders}");

    // P03: the CLI sees the same link; relinking returns it unchanged.
    let args = [
        "project",
        "folder",
        "list",
        "--project-id",
        &website,
        "--json",
    ];
    let listed = cli(home, &args).await;
    evidence.cli("P03.list", &args, &listed);
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    assert_eq!(paths(&listed.envelope()), [site_path.as_str()]);
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        &website,
        "--path",
        &site_path,
        "--json",
    ];
    let again = cli(home, &args).await;
    evidence.cli("P03.relink", &args, &again);
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert_eq!(again.envelope()["data"]["created"], false);
    assert_eq!(again.envelope()["data"]["folder"]["folderId"], site_folder);
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        &website,
        "--path",
        &docs_path,
        "--name",
        "Docs",
    ];
    let docs_link = cli(home, &args).await;
    evidence.cli("P03.link", &args, &docs_link);
    assert_eq!(docs_link.code, 0, "{}", docs_link.stderr);
    assert_eq!(docs_link.envelope()["data"]["folder"]["name"], "Docs");

    // P04: only an absolute path to an existing folder is linked.
    let file_path = site.join("README.md").display().to_string();
    let missing = folders.path().join("missing").display().to_string();
    for (case, path) in [
        ("relative", "site"),
        ("missing", missing.as_str()),
        ("file", file_path.as_str()),
    ] {
        let args = [
            "project",
            "folder",
            "link",
            "--project-id",
            &website,
            "--path",
            path,
        ];
        let refused = cli(home, &args).await;
        evidence.cli(&format!("P04.{case}"), &args, &refused);
        assert_eq!(refused.code, 2, "{case}: {}", refused.stdout);
        assert_error(&refused.envelope(), "invalid_arguments");
    }
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        "proj_nope",
        "--path",
        &docs_path,
    ];
    let unknown = cli(home, &args).await;
    evidence.cli("P04.unknown_project", &args, &unknown);
    assert_error(&unknown.envelope(), "not_found");

    // P06: unlinking keeps the files on disk and drops them from the Library.
    let indexed: i64 = library_rows(home, &website, &site_folder).await;
    evidence.record("P06.indexed", "db", json!({"libraryFiles": indexed}));
    assert!(indexed > 0, "the linked folder was not indexed");
    let args = [
        "project",
        "folder",
        "unlink",
        "--project-id",
        &website,
        "--path",
        &site_path,
        "--json",
    ];
    let unlinked = cli(home, &args).await;
    evidence.cli("P06.unlink", &args, &unlinked);
    let unlinked = unlinked.envelope();
    assert_eq!(unlinked["status"], "succeeded", "{unlinked}");
    assert_eq!(unlinked["data"]["keptOnDisk"], true);
    assert!(site.join("README.md").exists(), "unlink deleted files");
    assert_eq!(library_rows(home, &website, &site_folder).await, 0);
    let args = [
        "project",
        "folder",
        "unlink",
        "--project-id",
        &website,
        "--folder-id",
        &site_folder,
    ];
    let twice = cli(home, &args).await;
    evidence.cli("P06.unlink_twice", &args, &twice);
    assert_error(&twice.envelope(), "not_found");
    let args = ["project", "get", "--project-id", &website, "--json"];
    let got = cli(home, &args).await;
    evidence.cli("P06.get", &args, &got);
    let got = got.envelope();
    let remaining: Vec<&str> = got["data"]["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(remaining, [docs_path.as_str()]);

    // P07: the shell form of unlink waits for the user.
    let shell = format!("rushdino project folder unlink --project-id {website} --path {docs_path}");
    let reason = rushdino_security::shell_danger::dangerous(&shell);
    evidence.record(
        "P07.shell",
        "detector",
        json!({"command": shell, "reason": reason}),
    );
    assert_eq!(reason, Some("unlinks a Project folder"));

    let dir = write_evidence(
        "project_folders",
        &json!({"test": "project_folders", "commit": head_commit()}),
        &evidence.events,
        "cargo test -p rushdino-cli --test it project_folders::\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}

async fn library_rows(home: &std::path::Path, project: &str, root: &str) -> i64 {
    let url = format!("sqlite://{}?mode=ro", home.join("data.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.expect("open db");
    let count =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_files WHERE project_id = ? AND root = ?")
            .bind(project)
            .bind(root)
            .fetch_one(&pool)
            .await
            .expect("count library rows");
    pool.close().await;
    count
}
