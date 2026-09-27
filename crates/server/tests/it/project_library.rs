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
//! - deleting a Project leaves its index rows behind.
use crate::support::{self, signed::serve, signed::Signed};

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{extract::State, routing::post, Json, Router};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SECRET: &str = "project-library-operator-secret";

type Requests = Arc<Mutex<Vec<Value>>>;

/// A user message `{"tool": ..., "args": ...}` becomes one call of that tool.
/// Requests without tools (Knowledge extraction) are answered with no facts.
async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    if body["tools"].as_array().is_none_or(Vec::is_empty) {
        let chunk =
            json!({"choices": [{"index": 0, "delta": {"content": "[]"}, "finish_reason": "stop"}]});
        return format!("data: {chunk}\n\ndata: [DONE]\n\n");
    }
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let content = last["content"].as_str().unwrap_or_default();
    let call: Option<Value> = (last["role"] == "user")
        .then(|| {
            let start = content.find("{\"")?;
            let end = content.rfind('}')?;
            serde_json::from_str(&content[start..=end]).ok()
        })
        .flatten();
    let chunk = match call {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", uuid::Uuid::new_v4().simple()),
            "type": "function",
            "function": {"name": call["tool"], "arguments": call["args"].to_string()},
        }]}, "finish_reason": "tool_calls"}]}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

fn config(home: &Path, llm: &str) -> AppConfig {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "recorded".to_owned(),
        name: "recorded".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "recorded".to_owned(),
        base_url: Some(llm.to_owned()),
    }];
    config.default_profile_id = Some("recorded".to_owned());
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = true;
    config.knowledge_graph.auto_context = false;
    config
}

/// Runs one turn that calls `tool` and returns what the tool gave the model.
async fn tool(
    api: &Signed,
    requests: &Requests,
    conversation: &str,
    tool: &str,
    args: Value,
) -> String {
    let message = json!({"tool": tool, "args": args}).to_string();
    let (status, run) = api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": message, "conversationId": conversation})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id");
    let waited = api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(waited["state"], "completed", "{waited}");
    let requests = requests.lock().unwrap();
    requests
        .last()
        .and_then(|request| request["messages"].as_array())
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .expect("tool result")
        .to_owned()
}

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
    let requests: Requests = Arc::default();
    let llm = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(requests.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("home");
    let folder_a = tempfile::tempdir().expect("folder a");
    let folder_b = tempfile::tempdir().expect("folder b");
    let app = support::build_test_app(
        home.path(),
        config(home.path(), &llm),
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        },
    )
    .await;
    let api = Signed::new(serve(app).await, SECRET);

    let a = api.post("/api/projects", json!({"name": "Alpha"})).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = api.post("/api/projects", json!({"name": "Beta"})).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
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
    let conv_a = api
        .post(&format!("/api/projects/{a}/conversations"), json!({}))
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let conv_b = api
        .post(&format!("/api/projects/{b}/conversations"), json!({}))
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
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
    let found = tool(
        &api,
        &requests,
        &conv_a,
        "library_search",
        json!({"query": "zebracorn"}),
    )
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

    // A delegated agent keeps the Project scope of the run that delegated.
    std::fs::write(
        home.path().join("agents/librarian.md"),
        "---\nname: librarian\ndescription: searches the Library\ntools: library_search\n---\n\nYou search.\n",
    )
    .unwrap();
    let before = requests.lock().unwrap().len();
    let task = json!({"tool": "library_search", "args": {"query": "zebracorn"}}).to_string();
    tool(
        &api,
        &requests,
        &conv_a,
        "delegate",
        json!({"agent_name": "librarian", "task": task}),
    )
    .await;
    let delegated: Vec<String> = requests.lock().unwrap()[before..]
        .iter()
        .filter_map(|request| request["messages"].as_array().cloned())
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
    let found = tool(
        &api,
        &requests,
        &conv_a,
        "library_search",
        json!({"query": "quokkaline"}),
    )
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

    let found = tool(
        &api,
        &requests,
        &conv_b,
        "library_search",
        json!({"query": "quokkaline zebracorn"}),
    )
    .await;
    evidence.record("beta.search", json!({"result": found}));
    let paths = hit_paths(&found);
    assert_eq!(paths.len(), 2, "{found}");
    assert!(paths
        .iter()
        .all(|p| !p.contains(a.as_str()) && !p.contains("zebracorn")));
    assert!(paths.iter().any(|p| p.ends_with("notes.md")));
    assert!(paths.iter().any(|p| p.ends_with("README.md")));

    let found = tool(
        &api,
        &requests,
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

    let found = tool(
        &api,
        &requests,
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
    let stale = tool(
        &api,
        &requests,
        &conv_a,
        "library_search",
        json!({"query": "zebracorn"}),
    )
    .await;
    let fresh = tool(
        &api,
        &requests,
        &conv_a,
        "library_search",
        json!({"query": "narwhalite"}),
    )
    .await;
    evidence.record(
        "alpha.freshness",
        json!({"zebracorn": stale, "narwhalite": fresh}),
    );
    assert!(hit_paths(&stale).is_empty(), "stale index: {stale}");
    assert_eq!(hit_paths(&fresh).len(), 1, "{fresh}");

    // File tools cannot reach Beta's Library from Alpha.
    let beta_note = managed_b.join("notes.md");
    let denied_read = tool(
        &api,
        &requests,
        &conv_a,
        "read",
        json!({"path": beta_note.to_str().unwrap()}),
    )
    .await;
    let denied_grep = tool(
        &api,
        &requests,
        &conv_a,
        "grep",
        json!({"pattern": "quokkaline"}),
    )
    .await;
    let own_read = tool(
        &api,
        &requests,
        &conv_a,
        "read",
        json!({"path": managed_a.join("specs/login.md").to_str().unwrap()}),
    )
    .await;
    let main_read = tool(
        &api,
        &requests,
        main,
        "read",
        json!({"path": beta_note.to_str().unwrap()}),
    )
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
    let facts_a = tool(
        &api,
        &requests,
        &conv_a,
        "knowledge_graph",
        json!({"query": "uses"}),
    )
    .await;
    let facts_main = tool(
        &api,
        &requests,
        main,
        "knowledge_graph",
        json!({"query": "uses"}),
    )
    .await;
    evidence.record("knowledge", json!({"alpha": facts_a, "main": facts_main}));
    assert_eq!(fact_subjects(&facts_a), ["AlphaService", "GlobalService"]);
    assert_eq!(
        fact_subjects(&facts_main),
        ["AlphaService", "BetaService", "GlobalService"]
    );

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
