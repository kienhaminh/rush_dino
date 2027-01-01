//! What the app does for a running page of My Space: keeps its data ([`page_data`]), calls the
//! user's connectors for it and asks the bot. The page sends one JSON message for each; what it
//! may do is decided here and on the server, never in the page.
use super::page_data::{self, Changes, Items};
use crate::client::{ApiClient, ApiError, PageFiles};
use crate::models::canvas::markup;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The name of the page's `<meta>` that lists the connector tools it calls.
const META: &str = "rushdino";
/// A page that saves on and on writes its file this often.
const SAVE_EVERY: Duration = Duration::from_millis(500);
/// How long a click counts as the reason for what the page then asks.
const ACT_LASTS: Duration = Duration::from_secs(60);
const ANSWER_LIMIT: Duration = Duration::from_secs(300);
/// What a page may ask for in a minute, so one that loops costs little.
const MINUTE: Duration = Duration::from_secs(60);
const CALLS: usize = 120;
const QUESTIONS: usize = 20;

/// What the page asks for.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Request {
    Save { changes: Changes },
    Call { tool: String, input: Value },
    Ask { question: String },
}

/// What the user last did in the page.
#[derive(Clone, Serialize, Deserialize)]
struct PageAct {
    control: String,
    around: String,
}

#[derive(Default)]
struct State {
    /// What the page has, once it has asked for it.
    known: Option<Items>,
    /// What it changed that is not in the file yet.
    unsaved: Changes,
    tools: HashSet<String>,
    act: Option<(Instant, PageAct)>,
    calls: VecDeque<Instant>,
    questions: VecDeque<Instant>,
}

struct Host {
    api: ApiClient,
    runtime: tokio::runtime::Handle,
    space: String,
    root: PathBuf,
    page: String,
    for_bot: AtomicBool,
    /// The page is only looked at: it saves nothing, asks nothing and changes nothing.
    looked_at: AtomicBool,
    state: Mutex<State>,
    /// Held while the data file is written.
    writing: tokio::sync::Mutex<()>,
}

/// One running page's side of the app. Clones are the same page.
#[derive(Clone)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct PageHost(Arc<Host>);

fn within(times: &mut VecDeque<Instant>, most: usize) -> bool {
    while times.front().is_some_and(|at| at.elapsed() > MINUTE) {
        times.pop_front();
    }
    let within = times.len() < most;
    if within {
        times.push_back(Instant::now());
    }
    within
}

/// The server's sentence without the part of it that failed.
fn sentence(error: ApiError) -> String {
    ["agent error: ", "provider error: "]
        .iter()
        .find_map(|part| error.message.strip_prefix(part))
        .unwrap_or(&error.message)
        .to_owned()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl PageHost {
    pub(in crate::client) fn new(
        api: ApiClient,
        runtime: tokio::runtime::Handle,
        space: &str,
        root: PathBuf,
        page: &str,
    ) -> Self {
        Self(Arc::new(Host {
            api,
            runtime,
            space: space.to_owned(),
            root,
            page: page.to_owned(),
            for_bot: AtomicBool::new(false),
            looked_at: AtomicBool::new(false),
            state: Mutex::default(),
            writing: tokio::sync::Mutex::default(),
        }))
    }

    /// The page as a bot looks at it.
    pub fn for_bot(self) -> Self {
        self.0.for_bot.store(true, Ordering::Relaxed);
        self.0.looked_at.store(true, Ordering::Relaxed);
        self
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|held| held.into_inner())
    }

    /// The page's path in its Space, which is also where its address starts from.
    pub fn page(&self) -> &str {
        &self.0.page
    }

    /// Everything in the Space a page may load.
    pub fn files(&self) -> PageFiles {
        PageFiles::new(self.0.root.clone(), "")
    }

    /// The file its data is in.
    pub fn data_file(&self) -> String {
        page_data::data_file(&self.0.page)
    }

    /// Runs `work` for the page away from the main thread.
    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.0.runtime.spawn(work);
    }

    /// What runs next is an `earlier` version of the page, which is only looked at.
    pub fn earlier(&self, earlier: bool) {
        let looked_at = earlier || self.0.for_bot.load(Ordering::Relaxed);
        self.0.looked_at.store(looked_at, Ordering::Relaxed);
    }

    /// The page runs this text from now on, and may call the tools it names.
    pub fn runs(&self, text: &str) {
        let mut state = self.state();
        state.tools = markup::meta(text, META)
            .unwrap_or_default()
            .split([' ', ',', '\n', '\t'])
            .filter(|tool| !tool.is_empty())
            .map(str::to_owned)
            .collect();
        state.act = None;
    }

    /// The user used a control of the page.
    pub fn acted(&self, act: &str) {
        if let Ok(act) = serde_json::from_str(act) {
            self.state().act = Some((Instant::now(), act));
        }
    }

    /// What the data file holds, with what the page changed since. Changes that reach the file
    /// while it is read are in one or the other.
    pub fn kept(&self) -> Result<Items, String> {
        let before = self.state().unsaved.clone();
        let for_bot = self.0.for_bot.load(Ordering::Relaxed);
        let mut items = page_data::read(&self.0.root, &self.0.page, for_bot)?;
        let after = self.state().unsaved.clone();
        for (key, text) in before.into_iter().chain(after) {
            match text {
                Some(text) => items.insert(key, text),
                None => items.remove(&key),
            };
        }
        Ok(items)
    }

    /// The page's data as it starts, as JSON, and what is wrong with its file.
    pub fn data(&self) -> (String, Option<String>) {
        let (items, problem) = match self.kept() {
            Ok(items) => (items, None),
            Err(problem) => (Items::new(), Some(problem)),
        };
        let data = json!(items).to_string();
        self.state().known = Some(items);
        (data, problem)
    }

    /// What someone else changed in the data file since the page last heard, as JSON.
    pub async fn changed(&self) -> Result<Option<String>, String> {
        let _turn = self.0.writing.lock().await;
        let host = self.clone();
        let now = tokio::task::spawn_blocking(move || host.kept())
            .await
            .map_err(|e| e.to_string())??;
        let mut state = self.state();
        let Some(known) = &mut state.known else {
            return Ok(None);
        };
        let gone = known.keys().filter(|key| !now.contains_key(*key));
        let mut changes: Changes = gone.map(|key| (key.clone(), None)).collect();
        for (key, text) in &now {
            if known.get(key) != Some(text) {
                changes.insert(key.clone(), Some(text.clone()));
            }
        }
        *known = now;
        Ok((!changes.is_empty()).then(|| json!(changes).to_string()))
    }

    /// Does what the page asks in `request` and gives it the answer.
    pub async fn answer(&self, request: &str) -> Result<String, String> {
        match serde_json::from_str(request).map_err(|e| e.to_string())? {
            Request::Save { changes } => self.save(changes).await.map(|()| String::new()),
            Request::Call { tool, input } => self.call(tool, input).await,
            Request::Ask { question } => self.ask(question).await,
        }
    }

    async fn save(&self, changes: Changes) -> Result<(), String> {
        if self.0.looked_at.load(Ordering::Relaxed) {
            return Ok(());
        }
        {
            let mut state = self.state();
            let known = state.known.get_or_insert_default();
            for (key, text) in &changes {
                match text {
                    Some(text) => known.insert(key.clone(), text.clone()),
                    None => known.remove(key),
                };
            }
            state.unsaved.extend(changes);
        }
        // Whoever has the turn writes what all of them changed.
        let _turn = self.0.writing.lock().await;
        let batch = self.state().unsaved.clone();
        if batch.is_empty() {
            return Ok(());
        }
        let (host, written) = (self.0.clone(), batch.clone());
        self.0
            .api
            .disk(&self.0.space, true, move |root| {
                page_data::write(&host.api, &host.space, root, &host.page, &written)
            })
            .await
            .map_err(|error| error.message)?;
        self.state()
            .unsaved
            .retain(|key, text| batch.get(key) != Some(text));
        tokio::time::sleep(SAVE_EVERY).await;
        Ok(())
    }

    async fn call(&self, tool: String, input: Value) -> Result<String, String> {
        if !input.is_object() {
            return Err(format!("The input of {tool} must be an object"));
        }
        let act = {
            let mut state = self.state();
            if !state.tools.contains(&tool) {
                return Err(format!(
                    "This page does not say that it uses {tool}. Name it in the page's head: \
                     <meta name=\"{META}\" content=\"{tool}\">, with a space between names"
                ));
            }
            if !within(&mut state.calls, CALLS) {
                return Err(format!("A page makes at most {CALLS} calls a minute"));
            }
            let looked_at = self.0.looked_at.load(Ordering::Relaxed);
            let act = state.act.as_ref().filter(|_| !looked_at);
            act.filter(|(at, _)| at.elapsed() < ACT_LASTS)
                .map(|(_, act)| act.clone())
        };
        let page = &self.0.page;
        let call = json!({ "page": page, "tool": tool, "arguments": input, "act": act });
        self.post("/api/pages/call", call, "result").await
    }

    async fn ask(&self, question: String) -> Result<String, String> {
        if self.0.looked_at.load(Ordering::Relaxed) {
            return Err("A page asks nothing while it is only looked at".to_owned());
        }
        if !within(&mut self.state().questions, QUESTIONS) {
            return Err(format!(
                "A page asks at most {QUESTIONS} questions a minute"
            ));
        }
        let question = json!({ "question": question });
        self.post("/api/pages/ask", question, "answer").await
    }

    async fn post(&self, route: &str, body: Value, field: &str) -> Result<String, String> {
        let reply: Value = self
            .0
            .api
            .post_json_waiting(route, &body, ANSWER_LIMIT)
            .await
            .map_err(sentence)?;
        Ok(reply[field].as_str().unwrap_or_default().to_owned())
    }
}

impl ApiClient {
    /// The app's side of the page at `path` while it runs.
    pub fn space_page_host(
        &self,
        id: &str,
        path: &str,
        runtime: tokio::runtime::Handle,
    ) -> Result<PageHost, ApiError> {
        let root = self.local_space_root(id)?;
        Ok(PageHost::new(self.clone(), runtime, id, root, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::spaces::FolderSpace;
    use axum::{Json, Router, extract::State as Shared, http::StatusCode, routing::post};
    use std::path::Path;

    const SPACE: &str = FolderSpace::PERSONAL_ID;

    /// A page in a My Space of its own; `key` is the client's.
    async fn page(url: &str, key: &str, text: &str) -> (ApiClient, PathBuf, PageHost) {
        let api = ApiClient::new(url, &key.repeat(32)).unwrap();
        api.personal_space().await.unwrap();
        let root = api.local_space_path(SPACE, "").unwrap().join(key);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("plan.html"), text).unwrap();
        let runtime = tokio::runtime::Handle::current();
        let path = format!("{key}/plan.html");
        let host = api.space_page_host(SPACE, &path, runtime).unwrap();
        host.runs(text);
        (api, root, host)
    }

    fn save(changes: Value) -> String {
        json!({ "do": "save", "changes": changes }).to_string()
    }

    fn kept(root: &Path) -> String {
        std::fs::read_to_string(root.join("plan.data.json")).unwrap()
    }

    // Failure cases: the file is one long line of escaped text no one can edit; a value changes on
    // its way there and back; what a bot wrote is lost with the page's next save, or never told;
    // a file with a slip in it is written over.
    #[tokio::test]
    async fn page_host_persists_json_detects_external_changes_and_protects_corrupt_files() {
        let (_, root, host) = page("http://127.0.0.1:1", "6a", "<p>").await;
        assert_eq!(host.data(), ("{}".into(), None));
        assert!(!root.join("plan.data.json").exists());

        let odd = json!({
            "tasks": r#"[{"title":"Gửi báo cáo","done":false}]"#, "count": "3", "name": "Lan",
            "spaced": "{ \"a\": 1 }", "quoted": "\"x\"", "long": "12345678901234567890123",
            "last": "null", "empty": "",
        });
        host.answer(&save(odd.clone())).await.unwrap();
        assert!(
            kept(&root).starts_with("{\n  \"count\": 3,\n"),
            "{}",
            kept(&root)
        );
        assert!(kept(&root).contains("\"title\": \"Gửi báo cáo\""));
        let read: Value = serde_json::from_str(&host.data().0).unwrap();
        assert_eq!(read, odd);
        assert_eq!(host.changed().await, Ok(None), "its own save is no news");

        std::fs::write(
            root.join("plan.data.json"),
            r#"{"z": 1, "count": 4, "tasks": [], "name": "Lan"}"#,
        )
        .unwrap();
        let news: Value = serde_json::from_str(&host.changed().await.unwrap().unwrap()).unwrap();
        assert_eq!(news["count"], "4");
        assert_eq!((&news["tasks"], &news["z"]), (&json!("[]"), &json!("1")));
        assert_eq!(news["quoted"], Value::Null);
        assert!(news.get("name").is_none(), "{news}");
        let both = save(json!({ "count": "5", "name": null }));
        host.answer(&both).await.unwrap();
        assert_eq!(
            kept(&root),
            "{\n  \"z\": 1,\n  \"count\": 5,\n  \"tasks\": []\n}\n"
        );

        std::fs::write(root.join("plan.data.json"), "{\"z\": 1,}").unwrap();
        let (data, problem) = host.data();
        assert_eq!(data, "{}");
        assert!(problem.unwrap().contains("6a/plan.data.json"));
        let refused = host.answer(&save(json!({ "count": "6" }))).await;
        assert!(refused.unwrap_err().contains("neither load nor save"));
        assert_eq!(kept(&root), "{\"z\": 1,}");
        std::fs::write(root.join("plan.data.json"), "{\"z\": 1}").unwrap();
        assert_eq!(host.data().0, r#"{"count":"6","z":"1"}"#, "not lost");
    }

    // Failure cases: many quick saves write the file as often, or the last one is not in it.
    #[tokio::test]
    async fn page_host_coalesces_concurrent_saves_without_losing_latest_value() {
        let (_, root, host) = page("http://127.0.0.1:1", "6b", "<p>").await;
        let started = Instant::now();
        let saves = (0..50).map(|n| {
            let host = host.clone();
            tokio::spawn(async move { host.answer(&save(json!({ "n": n.to_string() }))).await })
        });
        for saved in saves.collect::<Vec<_>>() {
            saved.await.unwrap().unwrap();
        }
        assert!(
            started.elapsed() < SAVE_EVERY * 4,
            "{:?}",
            started.elapsed()
        );
        let known = host.state().known.clone().unwrap();
        assert_eq!(kept(&root), format!("{{\n  \"n\": {}\n}}\n", known["n"]));
    }

    #[tokio::test]
    async fn page_host_moves_and_deletes_sidecar_data_with_page_and_rejects_stale_saves() {
        let (api, root, host) = page("http://127.0.0.1:1", "6c", "<p>").await;
        host.answer(&save(json!({ "a": "1" }))).await.unwrap();
        api.rename_local_entry(SPACE, "6c/plan.html", "6c/week.html")
            .await
            .unwrap();
        assert!(!root.join("plan.data.json").exists());
        assert!(root.join("week.data.json").exists());
        // The page that ran is no more, and leaves nothing behind.
        let late = host.answer(&save(json!({ "a": "2" }))).await;
        assert!(late.is_err());
        assert!(!root.join("plan.data.json").exists());
        api.space_delete_entry(SPACE, "6c/week.html").await.unwrap();
        assert!(!root.join("week.data.json").exists());
    }

    // Failure cases: a bot's look at a page changes its data, spends on a question or shows the
    // bot what it may not read; an earlier version writes over what the page has now.
    #[tokio::test]
    async fn page_host_readonly_and_bot_modes_block_writes_asks_and_secrets() {
        let (api, root, host) = page("http://127.0.0.1:1", "6d", "<p>").await;
        std::fs::write(root.join("plan.data.json"), "{\"a\": 1}").unwrap();
        let runtime = tokio::runtime::Handle::current();
        let looked = api.space_page_host(SPACE, "6d/plan.html", runtime).unwrap();
        let looked = looked.for_bot();
        host.earlier(true);
        for page in [&host, &looked] {
            assert_eq!(page.data().0, r#"{"a":"1"}"#);
            page.answer(&save(json!({ "a": "2" }))).await.unwrap();
            assert_eq!(kept(&root), "{\"a\": 1}");
            let ask = page.answer(r#"{"do":"ask","question":"Hi"}"#).await;
            assert!(ask.unwrap_err().contains("only looked at"));
        }
        std::fs::write(
            root.join("plan.data.json"),
            "{\n  \"api_key\": \"sk-live-123456789\"\n}\n",
        )
        .unwrap();
        assert!(host.data().0.contains("sk-live"));
        let (data, problem) = looked.data();
        assert_eq!((data.as_str(), problem.is_some()), ("{}", true));
    }

    type Asked = Arc<Mutex<Vec<Value>>>;

    async fn call(
        Shared(asked): Shared<Asked>,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        asked.lock().unwrap().push(body.clone());
        if body["tool"] == "mail__send" && body["act"].is_null() {
            let error = "agent error: mail__send needs a click";
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": error })));
        }
        (StatusCode::OK, Json(json!({ "result": "[1]" })))
    }

    // Failure cases: a page uses an account its text says nothing of; a click from an hour ago, or
    // one in an earlier version, sends a mail; the page hears "HTTP 400" and not why.
    #[tokio::test]
    async fn page_host_enforces_meta_tool_allowlist_click_expiry_and_question_limit() {
        let asked = Asked::default();
        let app = Router::new()
            .route("/api/pages/call", post(call))
            .route(
                "/api/pages/ask",
                post(async |Json(body): Json<Value>| Json(json!({ "answer": body["question"] }))),
            )
            .with_state(asked.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let text = r#"<!doctype html><head><!-- <meta name="rushdino" content="mail__wipe"> -->
            <meta name='rushdino' content="mail__list, mail__send"><p>"#;
        let (_, _, host) = page(&url, "6e", text).await;
        let ask =
            |tool: &str| json!({ "do": "call", "tool": tool, "input": { "n": 1 } }).to_string();

        assert_eq!(host.answer(&ask("mail__list")).await, Ok("[1]".into()));
        assert_eq!(
            asked.lock().unwrap()[0],
            json!({ "page": "6e/plan.html", "tool": "mail__list", "arguments": { "n": 1 }, "act": null })
        );
        let refused = host.answer(&ask("mail__wipe")).await.unwrap_err();
        assert!(refused.contains("content=\"mail__wipe\""), "{refused}");
        assert_eq!(asked.lock().unwrap().len(), 1);

        assert_eq!(
            host.answer(&ask("mail__send")).await,
            Err("mail__send needs a click".into())
        );
        host.acted(r#"{"control":"Send","around":"To Lan"}"#);
        host.answer(&ask("mail__send")).await.unwrap();
        let act = asked.lock().unwrap().last().unwrap()["act"].clone();
        assert_eq!(act, json!({ "control": "Send", "around": "To Lan" }));
        if let Some((at, _)) = &mut host.state().act {
            *at -= ACT_LASTS;
        }
        assert!(host.answer(&ask("mail__send")).await.is_err());
        host.earlier(true);
        host.acted(r#"{"control":"Send","around":"To Lan"}"#);
        assert!(host.answer(&ask("mail__send")).await.is_err());

        host.earlier(false);
        assert!(host.answer(&ask("mail__send")).await.is_ok());
        host.runs("<p>");
        assert!(host.answer(&ask("mail__list")).await.is_err());
        let question = r#"{"do":"ask","question":"Hi"}"#;
        for _ in 0..QUESTIONS {
            assert_eq!(host.answer(question).await, Ok("Hi".into()));
        }
        assert!(host.answer(question).await.is_err());
    }
}
