use std::path::PathBuf;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::signed::Signed;

pub struct Evidence {
    events: Vec<Value>,
    dir: PathBuf,
    test: &'static str,
    test_filter: &'static str,
}

impl Evidence {
    pub fn new(test: &'static str, test_filter: &'static str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("project_pm");
        let dir = dir.join(test);
        std::fs::create_dir_all(&dir).expect("evidence directory");
        Self {
            events: Vec::new(),
            dir,
            test,
            test_filter,
        }
    }

    pub fn record(&mut self, case: &str, detail: Value) {
        self.events.push(json!({"case": case, "detail": detail}));
        self.persist();
    }

    fn persist(&self) {
        let artifact = json!({
            "test": self.test,
            "model": "recorded OpenAI-compatible stream; no live inference",
            "runtimeHome": "disposable tempdir",
            "events": self.events,
            "replay": format!("cargo test -p rushdino-server --test it {} -- --nocapture", self.test_filter)
        });
        std::fs::write(
            self.dir.join("evidence.json"),
            serde_json::to_vec_pretty(&artifact).expect("serialize evidence"),
        )
        .expect("write evidence");
    }

    pub async fn snapshot(&self, pool: &SqlitePool) {
        let path = self.dir.join("runtime.sqlite");
        if path.exists() {
            std::fs::remove_file(&path).expect("remove prior database artifact");
        }
        sqlx::query("VACUUM INTO ?1")
            .bind(path.to_string_lossy().as_ref())
            .execute(pool)
            .await
            .expect("write database artifact");
        self.persist();
    }
}

pub fn nonempty_string(value: &Value, field: &str) -> String {
    value[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| panic!("{field} must be a nonempty string: {value}"))
        .to_owned()
}

pub async fn wait_for_project_results(api: &Signed, run_ids: &[String]) -> Value {
    let ids: Vec<String> = run_ids
        .iter()
        .map(|run_id| format!("project-result-{run_id}"))
        .collect();
    let main = wait_for_messages(api, "desktop", &ids, || {}).await;
    let messages = main["messages"].as_array().expect("Main messages");
    for id in &ids {
        assert!(
            messages
                .iter()
                .any(|message| message["id"] == id.as_str() && message["role"] == "assistant"),
            "{id} is not Main's reply: {main}"
        );
    }
    main
}

/// Waits up to 10 seconds until every message in `ids` is in `conversation`
/// and returns the conversation; `poke` runs before each new poll.
pub async fn wait_for_messages(
    api: &Signed,
    conversation: &str,
    ids: &[String],
    poke: impl Fn(),
) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let found = api.get(&format!("/api/conversations/{conversation}")).await;
            let messages = found["messages"].as_array().expect("messages");
            if ids
                .iter()
                .all(|id| messages.iter().any(|message| message["id"] == id.as_str()))
            {
                return found;
            }
            poke();
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{ids:?} never reached {conversation}"))
}
