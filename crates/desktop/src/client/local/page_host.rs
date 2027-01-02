//! What the app does for a running page of Space: keeps its local sidecar data ([`page_data`]).
use super::page_data::{self, Changes, Items};
use crate::client::{ApiClient, ApiError, PageFiles};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// A page that saves repeatedly writes its file at most this often.
#[cfg(not(test))]
const SAVE_EVERY: Duration = Duration::from_millis(500);
#[cfg(test)]
const SAVE_EVERY: Duration = Duration::from_millis(5);

/// What the page asks for.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Request {
    Save { changes: Changes },
}

#[derive(Default)]
struct State {
    /// What the page has, once it has asked for it.
    known: Option<Items>,
    /// What it changed that is not in the file yet.
    unsaved: Changes,
}

struct Host {
    api: ApiClient,
    runtime: tokio::runtime::Handle,
    space: String,
    root: PathBuf,
    page: String,
    for_bot: AtomicBool,
    /// The page is only looked at: it saves nothing and changes nothing.
    looked_at: AtomicBool,
    state: Mutex<State>,
    /// Held while the data file is written.
    writing: tokio::sync::Mutex<()>,
    #[cfg(test)]
    writes: std::sync::atomic::AtomicUsize,
}

/// One running page's side of the app. Clones are the same page.
#[derive(Clone)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct PageHost(Arc<Host>);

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
            #[cfg(test)]
            writes: std::sync::atomic::AtomicUsize::new(0),
        }))
    }

    /// The page as read-only preview.
    pub fn for_bot(self) -> Self {
        self.0.for_bot.store(true, Ordering::Relaxed);
        self.0.looked_at.store(true, Ordering::Relaxed);
        self
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|held| held.into_inner())
    }

    /// The page's path in Space, which is also where its address starts from.
    pub fn page(&self) -> &str {
        &self.0.page
    }

    /// Everything in Space a page may load.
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
        #[cfg(test)]
        self.0.writes.fetch_add(1, Ordering::Relaxed);
        self.0
            .api
            .disk(&self.0.space, true, move |root| {
                page_data::write(root, &host.page, &written)
            })
            .await
            .map_err(|error| error.message)?;
        self.state()
            .unsaved
            .retain(|key, text| batch.get(key) != Some(text));
        tokio::time::sleep(SAVE_EVERY).await;
        Ok(())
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
    use serde_json::Value;
    use std::path::Path;

    const SPACE: &str = FolderSpace::PERSONAL_ID;

    async fn page(url: &str, key: &str, text: &str) -> (ApiClient, PathBuf, PageHost) {
        let api = ApiClient::new(url, &key.repeat(32)).unwrap();
        api.personal_space().await.unwrap();
        let root = api.local_space_path(SPACE, "").unwrap().join(key);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("plan.html"), text).unwrap();
        let runtime = tokio::runtime::Handle::current();
        let path = format!("{key}/plan.html");
        let host = api.space_page_host(SPACE, &path, runtime).unwrap();
        (api, root, host)
    }

    fn save(changes: Value) -> String {
        json!({ "do": "save", "changes": changes }).to_string()
    }

    fn kept(root: &Path) -> String {
        std::fs::read_to_string(root.join("plan.data.json")).unwrap()
    }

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

    #[tokio::test]
    async fn page_host_coalesces_concurrent_saves_without_losing_latest_value() {
        let (_, root, host) = page("http://127.0.0.1:1", "6b", "<p>").await;
        let saves = (0..50).map(|n| {
            let host = host.clone();
            tokio::spawn(async move { host.answer(&save(json!({ "n": n.to_string() }))).await })
        });
        for saved in saves.collect::<Vec<_>>() {
            saved.await.unwrap().unwrap();
        }
        let writes = host.0.writes.load(Ordering::Relaxed);
        assert!(
            (1..=4).contains(&writes),
            "expected 50 concurrent saves to coalesce into <=4 writes, got {writes}"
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
        let late = host.answer(&save(json!({ "a": "2" }))).await;
        assert!(late.is_err());
        assert!(!root.join("plan.data.json").exists());
        api.space_delete_entry(SPACE, "6c/week.html").await.unwrap();
        assert!(!root.join("week.data.json").exists());
    }

    #[tokio::test]
    async fn page_host_readonly_and_bot_modes_block_writes_and_secrets() {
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
}
