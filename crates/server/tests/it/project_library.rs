//! A Project's Library and Knowledge are visible to its own runs, to Main,
//! and to no other Project. Production `build_app_with_state`, real
//! migrations, HMAC, a recorded LLM at the HTTP seam that calls the real
//! tools. Evidence goes to `$CARGO_TARGET_TMPDIR/project_library/`.
//!
//! Failure modes this guards:
//! - a run in one Project finds another Project's Documents;
//! - Main cannot find a Project's Documents;
//! - search serves a stale index after a file is edited or deleted on disk;
//! - Git-ignored or non-text files in a linked folder are indexed;
//! - user text breaks FTS5 query syntax;
//! - `read` or `grep` reach another Project's Library by path;
//! - Knowledge from one Project leaks into another Project's queries;
//! - an agent the PM delegates to loses the Project scope;
//! - work outside any Project (no scope) can search Libraries;
//! - deleting a Project leaves its index rows behind;
//! - an unlinked folder is still found by search.
use crate::support::tool_llm::ToolHarness;

use std::{path::Path, time::Instant};

use reqwest::Method;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn hit_paths(result: &str) -> Vec<String> {
    let result: Value = serde_json::from_str(result).unwrap_or_else(|_| panic!("{result}"));
    result["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["path"].as_str().unwrap().to_owned())
        .collect()
}

fn fact_subjects(result: &str) -> Vec<String> {
    let result: Value = serde_json::from_str(result).unwrap_or_else(|_| panic!("{result}"));
    let mut subjects: Vec<String> = result["facts"]
        .as_array()
        .expect("facts")
        .iter()
        .map(|fact| fact["subject"].as_str().unwrap().to_owned())
        .collect();
    subjects.sort();
    subjects
}

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .status()
        .expect("git");
    assert!(status.success());
}

async fn seed_fact(pool: &sqlx::SqlitePool, name: &str, project: Option<&str>) {
    for sql in [
        "INSERT INTO kg_entities (id, canonical_name, normalized_name, first_seen_at, last_seen_at) \
         VALUES (?1, ?1, lower(?1), 'now', 'now')",
        "INSERT INTO kg_sources (id, source_type, source_ref, content_hash, updated_at, project_id) \
         VALUES (?1, 'conversation_message', ?1, 'hash', 'now', ?2)",
        "INSERT INTO kg_relations (id, subject_entity_id, predicate, object_entity_id, confidence, \
         support_count, first_seen_at, last_seen_at) \
         VALUES (?1, ?1, 'uses', 'database', 0.9, 1, 'now', 'now')",
        "INSERT INTO kg_relation_evidence (id, relation_id, source_id, snippet, created_at) \
         VALUES (?1, ?1, ?1, ?1 || ' uses the database', 'now')",
    ] {
        sqlx::query(sql)
            .bind(name)
            .bind(project)
            .execute(pool)
            .await
            .expect("seed fact");
    }
}

struct Evidence(Vec<Value>);

impl Evidence {
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_library_and_knowledge_are_isolated_per_project() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let folder_a = tempfile::tempdir().expect("folder a");
    let folder_b = tempfile::tempdir().expect("folder b");
    let h = ToolHarness::start(home.path(), |config| {
        config.knowledge_graph.enabled = true;
        config.knowledge_graph.auto_context = false;
    })
    .await;
    let api = &h.api;

    let (a, pm_a) = h.create_project("Alpha").await;
    let (b, pm_b) = h.create_project("Beta").await;
    for (project, folder) in [(&a, &folder_a), (&b, &folder_b)] {
        let (status, body) = api
            .call(
                Method::POST,
                &format!("/api/projects/{project}/folders"),
                Some(json!({"path": folder.path().to_str().unwrap()})),
            )
            .await;
        assert!(status.is_success(), "{body}");
    }
    let conv_a = pm_a;
    let conv_b = pm_b;
    let main = "desktop";

    // Alpha: a Spec in its managed folder and a linked Git repo with an ignored file.
    let managed_a = home.path().join("projects").join(&a).join("library");
    let managed_b = home.path().join("projects").join(&b).join("library");
    write(
        &managed_a.join("specs/login.md"),
        "# Login\nAC-1: sessions expire after zebracorn minutes.",
    );
    git(folder_a.path(), &["init", "-q"]);
    write(&folder_a.path().join(".gitignore"), "ignored.md\n");
    write(
        &folder_a.path().join("docs/overview.md"),
        "Alpha uses zebracorn tokens.",
    );
    write(
        &folder_a.path().join("ignored.md"),
        "zebracorn secret draft",
    );
    write(&folder_a.path().join("logo.png"), "zebracorn");
    for n in 0..2_000 {
        write(
            &folder_a.path().join(format!("src/mod_{n}.rs")),
            &format!("fn filler_{n}() {{}}"),
        );
    }
    // Beta: its own Documents, in both roots.
    write(
        &managed_b.join("notes.md"),
        "Beta quokkaline research note.",
    );
    write(
        &folder_b.path().join("README.md"),
        "Beta repo quokkaline readme.",
    );

    let started = Instant::now();
    let found = h
        .tool(&conv_a, "library_search", json!({"query": "zebracorn"}))
        .await;
    let cold_run_ms = started.elapsed().as_millis();
    let paths = hit_paths(&found);
    evidence.record(
        "alpha.search",
        json!({"result": found, "coldRunMs": cold_run_ms}),
    );
    assert_eq!(paths.len(), 2, "{found}");
    assert!(paths.iter().any(|p| p.ends_with("specs/login.md")));
    assert!(paths.iter().any(|p| p.ends_with("docs/overview.md")));

    // Main creates a reusable definition; delegation gives it a Project-scoped session.
    let specialist: Value = serde_json::from_str(
        &h.tool(
            "desktop",
            "spawn_agents",
            json!({"name":"librarian","description":"searches the Library","system_prompt":"You search the Project Library.","tools":"library_search","temperament":"calm"}),
        ).await,
    ).expect("global librarian");
    let librarian = specialist["agent"]["name"]
        .as_str()
        .expect("librarian identity");
    let before = h.requests.lock().unwrap().len();
    let task = json!({"tool": "library_search", "args": {"query": "zebracorn"}}).to_string();
    h.tool(
        &conv_a,
        "delegate",
        json!({"agent_name": librarian, "task": task}),
    )
    .await;
    let delegated: Vec<String> = h.requests.lock().unwrap()[before..]
        .iter()
        .filter_map(|request| request["messages"].as_array().cloned())
        .filter(|messages| {
            messages
                .iter()
                .rfind(|m| m["role"] == "user")
                .is_some_and(|m| m["content"] == task)
        })
        .flatten()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str().map(str::to_owned))
        .filter(|content| content.contains("\"hits\""))
        .collect();
    evidence.record("alpha.delegated_search", json!({"results": delegated}));
    assert!(!delegated.is_empty(), "the delegate never searched");
    assert!(
        delegated.iter().all(|result| hit_paths(result).len() == 2),
        "{delegated:?}"
    );

    let started = Instant::now();
    let found = h
        .tool(&conv_a, "library_search", json!({"query": "quokkaline"}))
        .await;
    let warm_run_ms = started.elapsed().as_millis();
    evidence.record(
        "alpha.foreign_search",
        json!({"result": found, "warmRunMs": warm_run_ms}),
    );
    assert!(
        hit_paths(&found).is_empty(),
        "Alpha found Beta's Documents: {found}"
    );
    assert!(
        warm_run_ms < 5_000,
        "warm search over 2 000 files took {warm_run_ms} ms"
    );

    let found = h
        .tool(
            &conv_b,
            "library_search",
            json!({"query": "quokkaline zebracorn"}),
        )
        .await;
    evidence.record("beta.search", json!({"result": found}));
    let searched: Value = serde_json::from_str(&found).unwrap();
    assert_eq!(searched["searched"]["projectName"], "Beta", "{found}");
    let paths = hit_paths(&found);
    assert_eq!(paths.len(), 2, "{found}");
    assert!(paths
        .iter()
        .all(|p| !p.contains(a.as_str()) && !p.contains("zebracorn")));
    assert!(paths.iter().any(|p| p.ends_with("notes.md")));
    assert!(paths.iter().any(|p| p.ends_with("README.md")));

    let found = h
        .tool(
            main,
            "library_search",
            json!({"query": "zebracorn quokkaline"}),
        )
        .await;
    evidence.record("main.search", json!({"result": found}));
    assert_eq!(
        hit_paths(&found).len(),
        4,
        "Main sees every Project: {found}"
    );
    // Every hit names its Project, so Main never reads one Project's document as another's.
    let labelled: Value = serde_json::from_str(&found).unwrap();
    assert_eq!(labelled["searched"], "every Project", "{found}");
    let mut owners: Vec<String> = labelled["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            assert_eq!(hit["layer"], "project", "{hit}");
            hit["projectName"].as_str().unwrap().to_owned()
        })
        .collect();
    owners.sort();
    assert_eq!(owners, ["Alpha", "Alpha", "Beta", "Beta"], "{found}");

    let found = h
        .tool(
            &conv_a,
            "library_search",
            json!({"query": "\"AND (zebracorn* OR"}),
        )
        .await;
    evidence.record("alpha.query_syntax", json!({"result": found}));
    assert_eq!(hit_paths(&found).len(), 2, "{found}");

    // Edits and deletions on disk show up on the next search.
    write(
        &managed_a.join("specs/login.md"),
        "# Login\nAC-1: sessions expire after 30 minutes.",
    );
    std::fs::remove_file(folder_a.path().join("docs/overview.md")).unwrap();
    write(
        &folder_a.path().join("docs/new.md"),
        "Fresh narwhalite decision.",
    );
    let stale = h
        .tool(&conv_a, "library_search", json!({"query": "zebracorn"}))
        .await;
    let fresh = h
        .tool(&conv_a, "library_search", json!({"query": "narwhalite"}))
        .await;
    evidence.record(
        "alpha.freshness",
        json!({"zebracorn": stale, "narwhalite": fresh}),
    );
    assert!(hit_paths(&stale).is_empty(), "stale index: {stale}");
    assert_eq!(hit_paths(&fresh).len(), 1, "{fresh}");

    // File tools cannot reach Beta's Library from Alpha.
    let beta_note = managed_b.join("notes.md");
    let denied_read = h
        .tool(
            &conv_a,
            "read",
            json!({"path": beta_note.to_str().unwrap()}),
        )
        .await;
    let denied_grep = h
        .tool(
            &conv_a,
            "grep",
            json!({"pattern": "quokkaline", "path": managed_b.to_str().unwrap()}),
        )
        .await;
    let own_read = h
        .tool(
            &conv_a,
            "read",
            json!({"path": managed_a.join("specs/login.md").to_str().unwrap()}),
        )
        .await;
    let main_read = h
        .tool(main, "read", json!({"path": beta_note.to_str().unwrap()}))
        .await;
    evidence.record(
        "file_tools",
        json!({"alphaReadsBeta": denied_read, "alphaGrepsHome": denied_grep, "alphaReadsOwn": own_read, "mainReadsBeta": main_read}),
    );
    assert!(
        denied_read.contains(&format!("Library of Project {b}")),
        "{denied_read}"
    );
    assert!(!denied_read.contains("quokkaline"));
    assert!(
        denied_grep.contains(&format!("Library of Project {b}")),
        "{denied_grep}"
    );
    assert!(own_read.contains("30 minutes"), "{own_read}");
    assert!(main_read.contains("quokkaline"), "{main_read}");

    // Knowledge: a Project sees its own and global facts, Main sees all.
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("database");
    sqlx::query("INSERT INTO kg_entities (id, canonical_name, normalized_name, first_seen_at, last_seen_at) VALUES ('database', 'database', 'database', 'now', 'now')")
        .execute(&pool)
        .await
        .unwrap();
    seed_fact(&pool, "AlphaService", Some(&a)).await;
    seed_fact(&pool, "BetaService", Some(&b)).await;
    seed_fact(&pool, "GlobalService", None).await;
    let facts_a = h
        .tool(&conv_a, "knowledge_graph", json!({"query": "uses"}))
        .await;
    let facts_main = h
        .tool(main, "knowledge_graph", json!({"query": "uses"}))
        .await;
    evidence.record("knowledge", json!({"alpha": facts_a, "main": facts_main}));
    assert_eq!(fact_subjects(&facts_a), ["AlphaService", "GlobalService"]);
    assert_eq!(
        fact_subjects(&facts_main),
        ["AlphaService", "BetaService", "GlobalService"]
    );

    // `rushdino knowledge search` (ADR 0052): Documents and facts in labelled layers. From Main,
    // each Project's own Documents and facts sit in its layer and global facts in `global`.
    let (status, knowledge) = api
        .call(
            Method::POST,
            "/api/agent-tools/knowledge",
            Some(json!({"args": {"query": "uses"}})),
        )
        .await;
    assert!(status.is_success(), "{knowledge}");
    evidence.record("knowledge.search", knowledge.clone());
    let subjects = |facts: &Value| -> Vec<String> {
        facts
            .as_array()
            .unwrap()
            .iter()
            .map(|fact| fact["subject"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(subjects(&knowledge["global"]["facts"]), ["GlobalService"]);
    assert_eq!(knowledge["global"]["documents"], json!([]));
    let layer = |name: &str| {
        knowledge["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|layer| layer["name"] == name)
            .unwrap_or_else(|| panic!("no {name} layer: {knowledge}"))
            .clone()
    };
    assert_eq!(subjects(&layer("Alpha")["facts"]), ["AlphaService"]);
    assert_eq!(subjects(&layer("Beta")["facts"]), ["BetaService"]);
    assert!(knowledge["precedence"]
        .as_str()
        .unwrap()
        .contains("document wins"));
    // Documents land in their own Project's layer.
    let (_, documents) = api
        .call(
            Method::POST,
            "/api/agent-tools/knowledge",
            Some(json!({"args": {"query": "zebracorn quokkaline"}})),
        )
        .await;
    let layers = documents["projects"].as_array().unwrap();
    assert!(!layers.is_empty(), "{documents}");
    for layer in layers {
        for hit in layer["documents"].as_array().unwrap() {
            assert_eq!(hit["projectId"], layer["projectId"], "{documents}");
        }
    }
    let beta = layers.iter().find(|layer| layer["name"] == "Beta").unwrap();
    assert_eq!(
        beta["documents"].as_array().unwrap().len(),
        2,
        "{documents}"
    );
    // Inside Project Alpha, only Alpha's layer and global facts.
    let (_, inside) = api
        .call(
            Method::POST,
            "/api/agent-tools/knowledge",
            Some(json!({"args": {"query": "uses"}, "projectId": a})),
        )
        .await;
    assert_eq!(inside["project"]["name"], "Alpha", "{inside}");
    assert_eq!(subjects(&inside["project"]["facts"]), ["AlphaService"]);
    assert!(inside.get("projects").is_none(), "{inside}");
    assert!(!inside.to_string().contains("BetaService"), "{inside}");

    // Deleting a Project drops its index rows.
    let (status, _) = api
        .call(Method::DELETE, &format!("/api/projects/{b}"), None)
        .await;
    assert!(status.is_success());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_fts WHERE project_id = ?")
        .bind(&b)
        .fetch_one(&pool)
        .await
        .unwrap();
    let files_left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_files WHERE project_id = ?")
            .bind(&b)
            .fetch_one(&pool)
            .await
            .unwrap();
    evidence.record("delete", json!({"ftsRows": left, "fileRows": files_left}));
    assert_eq!((left, files_left), (0, 0));

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project_library");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": "project_library_and_knowledge_are_isolated_per_project",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "linkedFiles": 2_004,
        "coldRunMs": cold_run_ms,
        "warmRunMs": warm_run_ms,
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "runtimeHome": "disposable tempdirs, removed after the test",
        "events": evidence.0.len(),
    });
    let events: String = evidence.0.iter().map(|e| format!("{e}\n")).collect();
    let files = [
        (
            "manifest.json",
            serde_json::to_string_pretty(&manifest).unwrap() + "\n",
        ),
        ("events.jsonl", events),
        (
            "REPLAY.txt",
            "cargo test -p rushdino-server --test it project_library:: -- --nocapture\n".to_owned(),
        ),
    ];
    let mut sums = String::new();
    for (name, content) in &files {
        std::fs::write(dir.join(name), content).expect("write evidence");
        sums.push_str(&format!(
            "{:x}  {name}\n",
            Sha256::digest(content.as_bytes())
        ));
    }
    std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unlinked_folder_leaves_the_library() {
    let home = tempfile::tempdir().expect("home");
    let folder = tempfile::tempdir().expect("folder");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project, pm) = h.create_project("Gamma").await;
    write(&folder.path().join("README.md"), "Gamma okapibrine readme.");
    let (status, linked) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/folders"),
            Some(json!({"path": folder.path().to_str().unwrap()})),
        )
        .await;
    assert!(status.is_success(), "{linked}");
    let found = h
        .tool(&pm, "library_search", json!({"query": "okapibrine"}))
        .await;
    assert_eq!(hit_paths(&found).len(), 1, "{found}");

    let folder_id = linked["id"].as_str().expect("folder id");
    let (status, body) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/projects/{project}/folders/{folder_id}"),
            None,
        )
        .await;
    assert!(status.is_success(), "{body}");

    let after = h
        .tool(&pm, "library_search", json!({"query": "okapibrine"}))
        .await;
    assert!(
        hit_paths(&after).is_empty(),
        "unlinked folder still found: {after}"
    );
    let indexed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_files WHERE root = ?")
        .bind(folder_id)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("count");
    assert_eq!(indexed, 0);
    assert!(folder.path().join("README.md").exists());
    h.stop().await;
}
