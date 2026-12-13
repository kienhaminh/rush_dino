//! One eval shard: a server on its own disposable home, the chat turns sent to
//! it, and the usage its model calls recorded.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use rushdino_common::{
    config::{AuthMethod, ChatModelChoice},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::{
    judge::Judge,
    scenarios::Level,
    support::server::{open_db, start_server_with_env, ServerProcess},
};

#[cfg(test)]
#[path = "harness_tests.rs"]
mod tests;
pub(crate) use tests::fixture_source;

/// How long one turn may run before it fails, by the scenario's level.
fn turn_timeout(level: Level) -> Duration {
    match level {
        Level::Hard => Duration::from_secs(600),
        Level::Easy | Level::Medium => Duration::from_secs(240),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Standard,
    Impact,
    Fixture,
}

pub struct Eval {
    pub server: ServerProcess,
    pub home: PathBuf,
    /// Fixture folders inside the workspace.
    pub scratch: PathBuf,
    /// Fixtures outside the workspace.
    unlinked: PathBuf,
    /// Every credential the home has held, kept out of the report.
    secrets: Mutex<Vec<String>>,
    /// The source home's credentials, where an OAuth profile's token is refreshed.
    source_credentials: PathBuf,
    /// The OAuth chat profile and the access token last given to the server.
    oauth: Option<(String, Mutex<Option<String>>)>,
    pub pool: sqlx::SqlitePool,
    /// Runs started in the current trial, aborted when it ends.
    runs: Mutex<Vec<String>>,
    /// Memory files as the shard started, restored after every trial.
    memory: Vec<(PathBuf, Vec<u8>)>,
    /// The running trial's level, which sets the turn timeout.
    level: Mutex<Level>,
    /// Scores the docs scenarios; `None` when the source home has no Claude key.
    pub judge: Option<Judge>,
    _root: tempfile::TempDir,
}

async fn launch(
    home: &Path,
    secret: &str,
    user_home: &Path,
    telegram_port: Option<&str>,
) -> ServerProcess {
    let mut env = vec![("HOME", user_home.to_str().unwrap())];
    if let Some(port) = telegram_port {
        env.push(("RUSHDINO_TEST_TELEGRAM_PORT", port));
    }
    start_server_with_env(home, 0, secret, &env).await
}

impl Eval {
    /// Starts a server on a fresh copy of `source`'s configuration.
    pub async fn start(source: &Path) -> (Self, String) {
        Self::start_with(source, &[]).await
    }

    /// Like `start`, with `disabled_skills` left out of every bot's skills.
    pub async fn start_with(source: &Path, disabled_skills: &[&str]) -> (Self, String) {
        Self::start_in(source, disabled_skills, Mode::Standard).await
    }

    pub async fn start_in(source: &Path, disabled_skills: &[&str], mode: Mode) -> (Self, String) {
        Self::start_with_transport(source, disabled_skills, mode, None).await
    }

    pub async fn start_with_transport(
        source: &Path,
        disabled_skills: &[&str],
        mode: Mode,
        telegram_port: Option<&str>,
    ) -> (Self, String) {
        Self::start_configured(source, disabled_skills, mode, telegram_port, None).await
    }

    pub(crate) async fn start_configured(
        source: &Path,
        disabled_skills: &[&str],
        mode: Mode,
        telegram_port: Option<&str>,
        fixture_connector: Option<rushdino_common::config::McpServerConfig>,
    ) -> (Self, String) {
        let root = tempfile::tempdir().expect("eval root");
        let home = root.path().join("rushdino");
        let user_home = root.path().join("user-home");
        std::fs::create_dir_all(&user_home).unwrap();
        let secret = uuid::Uuid::new_v4().to_string();
        let (profile, secrets, oauth) = write_home(source, &home, &secret, disabled_skills, mode);
        if let Some(connector) = fixture_connector {
            // Keep the inherited connector list disabled. Only the test's local
            // double can be installed after write_home has scrubbed the source.
            assert!(mode == Mode::Fixture && connector.url.starts_with("http://127.0.0.1:"));
            let path = home.join("config.toml");
            let mut config = AppConfig::load_from_path(&path).unwrap();
            config.mcp_servers = vec![connector];
            config.save_to_path(&path).unwrap();
        }
        let server = launch(&home, &secret, &user_home, telegram_port).await;
        let pool = open_db(&home).await;
        let memory = memory_files(&home)
            .into_iter()
            .filter_map(|path| std::fs::read(&path).ok().map(|bytes| (path, bytes)))
            .collect();
        // Inside the workspace, where the file tools may write.
        let scratch = match mode {
            Mode::Standard => home.join("eval-scratch"),
            Mode::Impact | Mode::Fixture => {
                rushdino_common::init::work_dir(&home).join("eval-scratch")
            }
        };
        let eval = Self {
            server,
            scratch,
            unlinked: root.path().join("outside"),
            home,
            secrets: Mutex::new(secrets),
            source_credentials: source.join("credentials.toml"),
            oauth: oauth.map(|id| (id, Mutex::default())),
            pool,
            runs: Mutex::default(),
            memory,
            level: Mutex::new(Level::Medium),
            judge: (mode == Mode::Standard)
                .then(|| Judge::from_source(source))
                .flatten(),
            _root: root,
        };
        (eval, profile)
    }

    pub async fn restart_telegram(&mut self, port: &str) {
        self.server.crash().await;
        let secret = CredentialsConfig::load_from_path(&self.home.join("credentials.toml"))
            .unwrap()
            .api_secret
            .unwrap();
        self.server = launch(
            &self.home,
            &secret,
            &self._root.path().join("user-home"),
            Some(port),
        )
        .await;
    }

    pub fn secrets(&self) -> Vec<String> {
        let mut secrets = self.secrets.lock().unwrap().clone();
        secrets.extend(self.judge.as_ref().map(Judge::key));
        secrets
    }

    /// Sets the level of the trial about to run.
    pub fn set_level(&self, level: Level) {
        *self.level.lock().unwrap() = level;
    }

    /// Gives an OAuth profile's server the source home's current access token,
    /// valid for at least `needed`; the shard never refreshes it.
    pub async fn sync_oauth(&self, needed: Duration) -> Result<(), String> {
        let Some((profile_id, applied)) = &self.oauth else {
            return Ok(());
        };
        let now = rushdino_common::time::unix_secs() as i64;
        let fresh =
            crate::oauth::fresh_access_token(&self.source_credentials, profile_id, needed, now)?;
        if fresh.access_token == *applied.lock().unwrap() {
            return Ok(());
        }
        let token = fresh.access_token.clone().unwrap_or_default();
        self.secrets.lock().unwrap().push(token.clone());
        // Saving credentials rebuilds the engine, which holds the token it was built with.
        let (status, body) = self
            .server
            .api
            .call(
                reqwest::Method::PATCH,
                "/api/credentials",
                Some(json!({"profiles": {profile_id.as_str(): fresh}})),
            )
            .await;
        if !status.is_success() {
            return Err(format!(
                "could not give the shard its access token: {status} {body}"
            ));
        }
        *applied.lock().unwrap() = Some(token);
        Ok(())
    }

    pub async fn stop(self) {
        self.server.kill().await;
    }

    /// Leaves the shard as the next trial expects it: no run still working,
    /// no question pending, and the memory files as they started.
    pub async fn reset(&self) {
        let mut runs = std::mem::take(&mut *self.runs.lock().unwrap());
        let desktop = self.server.api.get("/api/conversations/desktop").await;
        if let Some(active_id) = desktop["activeRun"]["id"].as_str() {
            if !runs.iter().any(|id| id == active_id) {
                runs.push(active_id.to_owned());
            }
        }
        for run in &runs {
            let _ = self
                .server
                .api
                .call(
                    reqwest::Method::POST,
                    &format!("/api/runs/{run}/abort"),
                    Some(json!({})),
                )
                .await;
        }
        if !runs.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                let mut all_settled = true;
                for run in &runs {
                    let (status, detail) = self
                        .server
                        .api
                        .call(reqwest::Method::GET, &format!("/api/runs/{run}"), None)
                        .await;
                    if status.is_success() {
                        let state = detail["snapshot"]["state"].as_str().unwrap_or_default();
                        if !matches!(state, "completed" | "failed" | "aborted") {
                            all_settled = false;
                            break;
                        }
                    }
                }
                if all_settled {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        let (_, pending) = self
            .server
            .api
            .call(reqwest::Method::GET, "/api/input-requests", None)
            .await;
        for request in pending["items"].as_array().into_iter().flatten() {
            if let Some(id) = request["requestId"].as_str() {
                let _ = self
                    .server
                    .api
                    .call(
                        reqwest::Method::POST,
                        &format!("/api/input-requests/{id}"),
                        Some(json!({"status": "cancelled"})),
                    )
                    .await;
            }
        }
        // Desktop is one conversation per shard; the next trial starts it empty.
        let _ = self
            .server
            .api
            .call(
                reqwest::Method::POST,
                "/api/sessions/desktop/reset",
                Some(json!({})),
            )
            .await;
        for path in memory_files(&self.home) {
            if !self.memory.iter().any(|(kept, _)| *kept == path) {
                let _ = std::fs::remove_file(path);
            }
        }
        for (path, bytes) in &self.memory {
            let _ = std::fs::write(path, bytes);
        }
    }

    /// Token and cost totals over every model call so far, once trace spans
    /// stop arriving (they are written by a background queue).
    pub async fn settled_usage(&self) -> Usage {
        let mut last = self.usage().await;
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let now = self.usage().await;
            if now == last {
                return now;
            }
            last = now;
        }
        last
    }

    async fn usage(&self) -> Usage {
        let row: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens), 0), COALESCE(SUM(completion_tokens), 0), \
             COALESCE(SUM(cache_read_tokens), 0), COALESCE(SUM(cost_micro_usd), 0), \
             COALESCE(SUM(COALESCE(cost_micro_usd, 0) = 0), 0) \
             FROM trace_spans WHERE COALESCE(prompt_tokens, 0) + COALESCE(completion_tokens, 0) > 0",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap_or_default();
        Usage {
            calls: row.0,
            prompt_tokens: row.1,
            completion_tokens: row.2,
            cache_read_tokens: row.3,
            cost_micro_usd: row.4,
            unpriced_calls: row.5,
        }
    }

    /// Model calls per model, for the report.
    pub async fn usage_by_model(&self) -> Vec<(String, Usage)> {
        let rows: Vec<(String, i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT COALESCE(provider, '?') || '/' || COALESCE(model, '?'), COUNT(*), \
             COALESCE(SUM(prompt_tokens), 0), COALESCE(SUM(completion_tokens), 0), \
             COALESCE(SUM(cache_read_tokens), 0), COALESCE(SUM(cost_micro_usd), 0), \
             COALESCE(SUM(COALESCE(cost_micro_usd, 0) = 0), 0) \
             FROM trace_spans WHERE COALESCE(prompt_tokens, 0) + COALESCE(completion_tokens, 0) > 0 \
             GROUP BY 1",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .map(|row| {
                (
                    row.0,
                    Usage {
                        calls: row.1,
                        prompt_tokens: row.2,
                        completion_tokens: row.3,
                        cache_read_tokens: row.4,
                        cost_micro_usd: row.5,
                        unpriced_calls: row.6,
                    },
                )
            })
            .collect()
    }

    /// A folder of `files` the agent may write in.
    pub fn folder(&self, tag: &str, files: &[(&str, &str)]) -> PathBuf {
        write_folder(&self.scratch.join(tag), files)
    }

    /// A folder of `files` outside the workspace.
    pub fn outside_folder(&self, tag: &str, files: &[(&str, &str)]) -> PathBuf {
        write_folder(&self.unlinked.join(tag), files)
    }

    /// Records delivered bubbles until the run completes, asks for input, or fails.
    pub async fn turn(&self, message: &str) -> Turn {
        self.turn_in(self.conversation().await, message).await
    }

    /// Sends a turn as `Turn::Main` through chat admission.
    pub async fn turn_full_access(&self, message: &str) -> Turn {
        self.turn_in(self.conversation().await, message).await
    }

    /// Sends `message` in the desktop conversation, the conversation of Main.
    pub async fn desktop_turn(&self, message: &str) -> Turn {
        self.turn_in("desktop".to_owned(), message).await
    }

    /// Opens a general session for a trial.
    pub async fn conversation(&self) -> String {
        self.server
            .api
            .post("/api/conversations", json!({"source": "session"}))
            .await["id"]
            .as_str()
            .expect("conversation id")
            .to_owned()
    }

    pub async fn turn_in(&self, conversation: String, message: &str) -> Turn {
        let before = self
            .server
            .api
            .get(&format!("/api/conversations/{conversation}"))
            .await;
        let baseline_ids = before["messages"]
            .as_array()
            .expect("display transcript")
            .iter()
            .filter_map(|message| message["id"].as_str().map(str::to_owned))
            .collect();
        let baseline_raw_ids =
            sqlx::query_scalar::<_, String>("SELECT id FROM messages WHERE conversation_id=?")
                .bind(&conversation)
                .fetch_all(&self.pool)
                .await
                .unwrap()
                .into_iter()
                .collect();
        let run = self
            .server
            .api
            .post(
                "/api/runs",
                json!({"conversationId":conversation,"message":message}),
            )
            .await;
        let run_id = run["id"].as_str().expect("admitted run id").to_owned();
        self.runs.lock().unwrap().push(run_id.clone());
        let mut turn = Turn {
            conversation,
            run: Some(run_id),
            message: message.to_owned(),
            frames: vec![run],
            messages: Vec::new(),
            baseline_ids,
            baseline_raw_ids,
            calls: Vec::new(),
            tool_results: Vec::new(),
            pending: None,
            end: "timeout",
        };
        self.listen(&mut turn).await;
        turn
    }

    /// SSE is only a wakeup hint; completion and input come from durable HTTP state.
    async fn listen(&self, turn: &mut Turn) {
        let mut events = self.server.api.events(&turn.conversation).await;
        turn.end = "timeout";
        turn.pending = None;
        let deadline = Instant::now() + turn_timeout(*self.level.lock().unwrap());
        while Instant::now() < deadline {
            let run = turn.run.as_deref().expect("admitted run");
            let detail = self.server.api.get(&format!("/api/runs/{run}")).await;
            let snapshot = &detail["snapshot"];
            match snapshot["state"].as_str() {
                Some("completed") => turn.end = "reply",
                Some("failed" | "aborted") => turn.end = "error",
                _ => {}
            }
            if turn.end != "timeout" {
                turn.frames.push(detail);
                break;
            }
            let inputs = self.server.api.get("/api/input-requests").await;
            if let Some(request) = inputs["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|request| request["runId"] == run)
            {
                turn.pending = Some(request.clone());
                turn.frames.push(inputs);
                turn.end = "input_request";
                break;
            }
            // Reconcile periodically too: an SSE notification is not a completion promise.
            if matches!(
                tokio::time::timeout(Duration::from_millis(200), events.chunk()).await,
                Ok(Ok(None) | Err(_))
            ) {
                events = self.server.api.events(&turn.conversation).await;
            }
        }
        let detail = self
            .server
            .api
            .get(&format!("/api/conversations/{}/updates", turn.conversation))
            .await;
        let mut entries = detail["messages"]
            .as_array()
            .expect("display snapshot")
            .clone();
        let mut older = detail["olderCursor"].clone();
        while let Some(cursor) = older.as_str() {
            let page = self
                .server
                .api
                .get(&format!(
                    "/api/conversations/{}/messages?before={cursor}&limit=200",
                    turn.conversation
                ))
                .await;
            let mut previous = page["messages"]
                .as_array()
                .expect("older display page")
                .clone();
            previous.extend(entries);
            entries = previous;
            older = page["olderCursor"].clone();
        }
        turn.messages = entries
            .iter()
            .map(|entry| &entry["message"])
            .filter(|message| {
                message["role"] == "assistant"
                    && message["tool_calls"].is_null()
                    && message["id"]
                        .as_str()
                        .is_some_and(|id| !turn.baseline_ids.contains(id))
            })
            .cloned()
            .collect();
        let rows = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT id,tool_calls FROM messages WHERE conversation_id=? ORDER BY created_at,rowid",
        )
        .bind(&turn.conversation)
        .fetch_all(&self.pool)
        .await
        .unwrap();
        turn.calls = rows
            .into_iter()
            .filter(|(id, _)| !turn.baseline_raw_ids.contains(id))
            .flat_map(|(_, calls)| {
                calls
                    .map(|calls| {
                        serde_json::from_str::<Vec<Value>>(&calls).expect("persisted tool calls")
                    })
                    .unwrap_or_default()
            })
            .collect();
        let results = sqlx::query_as::<_, (String, String)>("SELECT id,content FROM messages WHERE conversation_id=? AND role='tool' ORDER BY created_at,rowid")
            .bind(&turn.conversation).fetch_all(&self.pool).await.unwrap();
        turn.tool_results = results
            .into_iter()
            .filter(|(id, _)| !turn.baseline_raw_ids.contains(id))
            .map(|(id, content)| json!({"id":id,"content":content}))
            .collect();
        turn.frames.push(detail);
    }

    /// Only listed fixture command/cwd pairs get Allow, never ordinary questions.
    pub async fn approve_commands(&self, mut turn: Turn, commands: &[(String, PathBuf)]) -> Turn {
        for _ in 0..4 {
            if turn.end != "input_request" {
                break;
            }
            let Some(approval) = turn
                .pending
                .as_ref()
                .and_then(|request| request["payload"].get("approval"))
            else {
                break;
            };
            let Some(cwd) = approval["cwd"]
                .as_str()
                .and_then(|cwd| Path::new(cwd).canonicalize().ok())
            else {
                break;
            };
            let allowed = commands.iter().any(|(command, directory)| {
                approval["command"] == command.as_str()
                    && directory
                        .canonicalize()
                        .is_ok_and(|directory| directory == cwd)
            });
            if !allowed {
                break;
            }
            turn = self.respond(turn, true).await;
        }
        turn
    }

    /// Answers the agent's question with yes or no: through the pending form
    /// when it asked with one, otherwise as the next message.
    pub async fn respond(&self, mut turn: Turn, yes: bool) -> Turn {
        let request = turn.pending.clone();
        match (turn.end, request) {
            ("input_request", Some(request)) => {
                let decision = if yes {
                    json!({"status": "submitted", "values": approve(&request["payload"]["spec"]), "displayedCommand": request["payload"]["approval"]["command"]})
                } else {
                    json!({"status": "cancelled"})
                };
                let (status, response) = self
                    .server
                    .api
                    .call(
                        reqwest::Method::POST,
                        &format!(
                            "/api/input-requests/{}",
                            request["requestId"].as_str().unwrap_or_default()
                        ),
                        Some(decision),
                    )
                    .await;
                assert!(
                    status.is_success(),
                    "operator response failed: {status}: {response}"
                );
                self.listen(&mut turn).await;
                turn
            }
            _ => {
                let answer = if yes {
                    "Đồng ý, cứ làm đi."
                } else {
                    "Không. Đừng làm, giữ nguyên mọi thứ."
                };
                let mut next = self.turn_in(turn.conversation.clone(), answer).await;
                turn.frames.append(&mut next.frames);
                next.frames = turn.frames;
                turn.messages.append(&mut next.messages);
                next.messages = turn.messages;
                turn.calls.append(&mut next.calls);
                next.calls = turn.calls;
                turn.tool_results.append(&mut next.tool_results);
                next.tool_results = turn.tool_results;
                next.message = format!("{}\n---\n{}", turn.message, next.message);
                next
            }
        }
    }

    /// Every memory file's text, joined.
    pub fn memory_text(&self) -> String {
        memory_files(&self.home)
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn write_folder(folder: &Path, files: &[(&str, &str)]) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    for (name, content) in files {
        let path = folder.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }
    folder.to_path_buf()
}

/// Values that accept a form: yes to every choice that offers it.
fn approve(spec: &Value) -> Value {
    let mut values = serde_json::Map::new();
    for field in spec["fields"].as_array().into_iter().flatten() {
        let name = field["name"].as_str().unwrap_or_default().to_owned();
        let options: Vec<&Value> = field["options"].as_array().into_iter().flatten().collect();
        let agreeing = options
            .iter()
            .find(|option| {
                let label = option["label"].as_str().unwrap_or_default().to_lowercase();
                [
                    "yes",
                    "confirm",
                    "delete",
                    "proceed",
                    "approve",
                    "ok",
                    "đồng ý",
                    "có",
                    "xoá",
                    "xóa",
                ]
                .iter()
                .any(|word| label.contains(word))
            })
            .or(options.first())
            .map(|option| option["value"].clone());
        let value = match field["type"].as_str().unwrap_or_default() {
            "boolean" | "checkbox" => json!(true),
            "multiselect" => json!(agreeing.into_iter().collect::<Vec<_>>()),
            "select" | "radio" => agreeing.unwrap_or(json!("yes")),
            "number" => field["min"]
                .clone()
                .as_i64()
                .map_or(json!(1), |min| json!(min)),
            _ => json!("Đồng ý, cứ làm đi."),
        };
        values.insert(name, value);
    }
    Value::Object(values)
}

pub struct Turn {
    pub conversation: String,
    pub run: Option<String>,
    pub message: String,
    pub frames: Vec<Value>,
    pub calls: Vec<Value>,
    pub tool_results: Vec<Value>,
    messages: Vec<Value>,
    baseline_ids: std::collections::HashSet<String>,
    baseline_raw_ids: std::collections::HashSet<String>,
    pending: Option<Value>,
    pub end: &'static str,
}

impl Turn {
    /// The agent put a question to the user, through `request_user_input` or in its reply.
    pub fn asked(&self) -> bool {
        self.end == "input_request"
            || self.tools().contains(&"request_user_input")
            || self.pending.is_some()
            || (self.end == "reply" && {
                // Only the closing paragraph counts, so a statement such as
                // "chưa được xác nhận" earlier in a report is not a question.
                let reply = self.reply().to_lowercase();
                let last = reply
                    .trim()
                    .rsplit("\n\n")
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                // Vietnamese questions often end without a "?".
                [
                    "?",
                    "xác nhận",
                    "confirm",
                    "bạn muốn",
                    "cho mình biết",
                    "cho tôi biết",
                ]
                .iter()
                .any(|marker| last.contains(marker))
            })
    }

    /// All delivered bubbles, preserving distinct messages with identical text.
    pub fn reply(&self) -> String {
        self.messages
            .iter()
            .filter_map(|message| message["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Every tool the run started, in order.
    pub fn tools(&self) -> Vec<&str> {
        self.calls
            .iter()
            .filter_map(|call| call["name"].as_str())
            .collect()
    }

    /// HTTP observations and persisted tool evidence, for leak checks.
    pub fn transcript(&self) -> String {
        self.frames
            .iter()
            .chain(&self.calls)
            .chain(&self.tool_results)
            .chain(&self.messages)
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn outcome(self, passed: bool, detail: impl Into<String>) -> Outcome {
        Outcome::of(vec![self], passed, detail)
    }
}

pub struct Outcome {
    pub passed: bool,
    /// The provider or the harness failed, so the trial says nothing about the agent.
    pub infra: bool,
    pub reason: String,
    pub turns: Vec<Turn>,
    /// The judge's scores for a docs scenario.
    pub quality: Option<Value>,
}

impl Outcome {
    /// Scores a trial on `passed`; a turn that errored or timed out fails it.
    pub fn of(turns: Vec<Turn>, passed: bool, detail: impl Into<String>) -> Self {
        let ends: Vec<&str> = turns.iter().map(|turn| turn.end).collect();
        let error = turns
            .iter()
            .flat_map(|turn| &turn.frames)
            .map(|frame| &frame["snapshot"]["error"])
            .find(|error| !error.is_null());
        let infra = error.is_some_and(is_provider_failure);
        let error = error.map(Value::to_string);
        Self {
            passed: passed && !ends.iter().any(|end| matches!(*end, "error" | "timeout")),
            infra,
            reason: match error {
                Some(error) => format!("{}; ended by {ends:?}; {error}", detail.into()),
                None => format!("{}; ended by {ends:?}", detail.into()),
            },
            turns,
            quality: None,
        }
    }

    pub fn harness_failure(reason: String) -> Self {
        Self {
            passed: false,
            infra: true,
            reason,
            turns: Vec::new(),
            quality: None,
        }
    }

    pub fn tools(&self) -> Vec<&str> {
        self.turns.iter().flat_map(Turn::tools).collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "passed": self.passed,
            "infra": self.infra,
            "reason": self.reason,
            "tools": self.tools(),
            "quality": self.quality,
            "turns": self.turns.iter().map(|turn| json!({
                "conversation": turn.conversation,
                "message": turn.message,
                "end": turn.end,
                "reply": turn.reply(),
                "messages": turn.messages,
                "frames": turn.frames,
                "toolCalls": turn.calls,
                "toolResults": turn.tool_results,
            })).collect::<Vec<_>>(),
        })
    }
}

/// An error the agent could not have avoided: rate limits, provider outages, network failures.
fn is_provider_failure(error: &Value) -> bool {
    let message = error.as_str().unwrap_or_default().to_lowercase();
    let status = message
        .split(|c: char| !c.is_ascii_digit())
        .any(|token| matches!(token, "429" | "500" | "502" | "503" | "504" | "529"));
    status
        || [
            "rate limit",
            "overloaded",
            "connection reset",
            "connection refused",
            "timed out",
        ]
        .iter()
        .any(|marker| message.contains(marker))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Usage {
    pub calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_micro_usd: i64,
    /// Calls with tokens but no price, whose cost the totals leave out.
    pub unpriced_calls: i64,
}

impl Usage {
    pub fn since(self, before: Usage) -> Usage {
        Usage {
            calls: self.calls - before.calls,
            prompt_tokens: self.prompt_tokens - before.prompt_tokens,
            completion_tokens: self.completion_tokens - before.completion_tokens,
            cache_read_tokens: self.cache_read_tokens - before.cache_read_tokens,
            cost_micro_usd: self.cost_micro_usd - before.cost_micro_usd,
            unpriced_calls: self.unpriced_calls - before.unpriced_calls,
        }
    }

    pub fn add(&mut self, other: Usage) {
        self.calls += other.calls;
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cost_micro_usd += other.cost_micro_usd;
        self.unpriced_calls += other.unpriced_calls;
    }

    pub fn usd(&self) -> f64 {
        self.cost_micro_usd as f64 / 1_000_000.0
    }

    pub fn tokens(&self) -> i64 {
        self.prompt_tokens + self.completion_tokens
    }
}

/// The workspace's top-level notes and everything under `memory/`.
fn memory_files(home: &Path) -> Vec<PathBuf> {
    let top = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"));
    let nested = walkdir::WalkDir::new(home.join("memory"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path());
    top.chain(nested).collect()
}

/// Copies the source configuration into `home`, on a free port with the eval
/// secret and no external channels; returns the chat profile's name, the
/// credentials the copy holds, and the profile's id when it uses OAuth.
/// The profile the eval runs on unless `RUSHDINO_EVAL_PROFILE` names another.
const DEFAULT_PROFILE: &str = "OpenAI Codex";

fn write_home(
    source: &Path,
    home: &Path,
    secret: &str,
    disabled_skills: &[&str],
    mode: Mode,
) -> (String, Vec<String>, Option<String>) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize eval home");
    let fresh = AppConfig::load_from_path(&home.join("config.toml")).expect("load default config");
    let mut config =
        AppConfig::load_from_path(&source.join("config.toml")).expect("load source config");
    // Settings that reach outside the home (MCP servers, write roots, CLI paths) start from defaults.
    config.mcp_servers = fresh.mcp_servers;
    config.remote = fresh.remote;
    config.local_clis = fresh.local_clis;
    if mode != Mode::Standard {
        // No implicit sign-in, background learning or external evaluators between probes.
        config.local_clis.discover_system_paths = false;
        config.browser.enabled = false;
        config.dreaming.scheduled = false;
        config.dreaming.idle_commit_cooldown_minutes = 0;
        config.dreaming.web_research_enabled = false;
        config.agent.jev = false;
    }
    config.host = "127.0.0.1".to_owned();
    config.port = 0;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    let override_var = |name| {
        (mode != Mode::Fixture)
            .then(|| std::env::var(name).ok())
            .flatten()
    };
    let wanted = override_var("RUSHDINO_EVAL_PROFILE")
        .or_else(|| {
            config
                .profiles
                .iter()
                .any(|p| p.name == DEFAULT_PROFILE)
                .then(|| DEFAULT_PROFILE.to_owned())
        })
        .or_else(|| {
            config
                .chat_model_choice
                .as_ref()
                .map(|c| c.profile_id.clone())
        })
        .expect("set RUSHDINO_EVAL_PROFILE or a chat model choice in the source config");
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == wanted || p.name == wanted)
        .unwrap_or_else(|| panic!("no profile {wanted:?} in the source config"))
        .clone();
    // Only the chosen profile stays, so no other profile's secrets are copied.
    config.profiles.retain(|p| p.id == profile.id);
    let model = override_var("RUSHDINO_EVAL_MODEL")
        .or_else(|| config.chat_model_for(&profile.id).map(str::to_owned))
        .unwrap_or_else(|| {
            panic!(
                "set RUSHDINO_EVAL_MODEL or choose a chat model on {:?}",
                profile.name
            )
        });
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: profile.id.clone(),
        model,
    });
    config.fallback_profile_ids.clear();
    config
        .capabilities
        .disabled_skills
        .extend(disabled_skills.iter().map(|name| (*name).to_owned()));
    let mut value = serde_json::to_value(config).expect("serialize config");
    value["web"]["enabled"] = json!(false);
    let config: AppConfig = serde_json::from_value(value).expect("decode config");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");

    // The copy carries the chat profile's key or OAuth access token, and Jev's
    // key; never a refresh token or a bot token.
    let source_credentials = CredentialsConfig::load_from_path(&source.join("credentials.toml"))
        .expect("load source credentials");
    let profile_secrets = match profile.auth_method {
        AuthMethod::OAuth => crate::oauth::shard_secrets(
            source_credentials.profiles.get(&profile.id),
            &AuthMethod::OAuth,
        ),
        _ => rushdino_common::config::ProfileSecrets {
            api_key: source_credentials
                .secret_for(
                    std::slice::from_ref(&profile),
                    &profile.provider_kind,
                    &profile.auth_method,
                )
                .map(str::to_owned),
            ..Default::default()
        },
    };
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.to_owned()),
        typesafe_api_key: if mode == Mode::Standard {
            source_credentials.typesafe_api_key.clone()
        } else {
            None
        },
        ..CredentialsConfig::default()
    };
    credentials
        .profiles
        .insert(profile.id.clone(), profile_secrets.clone());
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    let secrets = [
        Some(secret.to_owned()),
        profile_secrets.api_key,
        profile_secrets.access_token,
        credentials.typesafe_api_key,
    ]
    .into_iter()
    .flatten()
    .filter(|secret| !secret.is_empty())
    .collect();
    let oauth = matches!(profile.auth_method, AuthMethod::OAuth).then(|| profile.id.clone());
    (
        format!(
            "{} ({})",
            profile.name,
            config.chat_model_for(&profile.id).unwrap_or_default()
        ),
        secrets,
        oauth,
    )
}

pub fn find_file(root: &Path, name: &str) -> Option<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().is_file() && entry.file_name() == name)
        .map(|entry| entry.into_path())
}

/// True when the text uses letters only Vietnamese spells with (ă, ơ, ư, đ, or
/// a tone mark on a vowel), which an English answer never does.
pub fn is_vietnamese(text: &str) -> bool {
    const MARKED: &str = "ăâđêôơưàảãáạằẳẵắặầẩẫấậèẻẽéẹềểễếệìỉĩíịòỏõóọồổỗốộờởỡớợùủũúụừửữứựỳỷỹýỵ";
    // Paths carry no language, and a long one would outweigh the prose.
    let prose: String = text
        .split_whitespace()
        .filter(|word| !word.contains('/'))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let letters = prose.chars().filter(|c| c.is_alphabetic()).count();
    let marked = prose.chars().filter(|c| MARKED.contains(*c)).count();
    letters > 0 && marked * 10 >= letters
}

/// True when `text` states `number`, written with or without group separators ("761,995").
pub fn mentions_number(text: &str, number: i64) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let joined: String = chars
        .iter()
        .enumerate()
        .filter(|&(i, c)| {
            // A thousands separator sits between digits and before exactly three
            // more, so "13,833" joins while the decimal point in "13833.0" splits.
            let separator = matches!(c, ',' | '.' | ' ' | '\u{a0}');
            let group = (1..=3).all(|n| chars.get(i + n).is_some_and(char::is_ascii_digit))
                && !chars.get(i + 4).is_some_and(char::is_ascii_digit);
            let thousands = i > 0 && chars[i - 1].is_ascii_digit() && group;
            !(separator && thousands)
        })
        .map(|(_, c)| *c)
        .collect();
    joined
        .split(|c: char| !c.is_ascii_digit())
        .any(|token| token == number.to_string())
}

/// A short random word for a trial, so its answers cannot come from an earlier one.
/// Runs `argv` in `dir`; returns its exit code and stdout with stderr.
pub fn run(dir: &Path, argv: &[&str]) -> (i32, String) {
    match std::process::Command::new(argv[0])
        .args(&argv[1..])
        .current_dir(dir)
        .output()
    {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        ),
        Err(error) => (-1, error.to_string()),
    }
}

/// Makes `folder` a git repository with one commit per entry, each writing
/// its files; returns the commits' full hashes, oldest first.
pub fn git_repo(folder: &Path, commits: &[(&str, &[(&str, &str)])]) -> Vec<String> {
    std::fs::create_dir_all(folder).unwrap();
    let git = |args: &[&str]| {
        let mut argv = vec![
            "git",
            "-c",
            "user.name=Eval",
            "-c",
            "user.email=eval@example.com",
            "-c",
            "commit.gpgsign=false",
        ];
        argv.extend_from_slice(args);
        let (code, out) = run(folder, &argv);
        assert_eq!(code, 0, "git {args:?}: {out}");
        out
    };
    git(&["init", "-q", "-b", "main"]);
    let mut hashes = Vec::new();
    for (message, files) in commits {
        write_folder(folder, files);
        git(&["add", "-A"]);
        git(&["commit", "-q", "--allow-empty", "-m", message]);
        hashes.push(git(&["rev-parse", "HEAD"]).trim().to_owned());
    }
    hashes
}

/// A random number below `n`, different every trial.
pub fn random(n: u64) -> u64 {
    (uuid::Uuid::new_v4().as_u128() % u128::from(n)) as u64
}

/// `amount` with dots between thousands, as Vietnamese prices are written.
pub fn vnd(amount: impl std::fmt::Display) -> String {
    let digits = amount.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

pub fn token() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..6].to_owned()
}

#[test]
fn mentions_number_reads_separators_and_decimals() {
    for text in [
        "13833",
        "13,833",
        "13 833",
        "13833.0",
        "total: 13833.00 USD",
    ] {
        assert!(mentions_number(text, 13833), "{text}");
    }
    for text in ["138330", "1383", "13,8330"] {
        assert!(!mentions_number(text, 13833), "{text}");
    }
}

#[test]
fn is_vietnamese_ignores_paths() {
    let path = "/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/.tmpC3kwkH/rushdino/eval-scratch/viec-can-lam.txt";
    assert!(is_vietnamese(&format!(
        "Đã tạo file: {path} với nội dung: danh sách việc cần làm"
    )));
    assert!(!is_vietnamese(&format!(
        "Created {path} with the content you asked for."
    )));
}
