use crate::support::tool_llm::ToolHarness;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

async fn record(h: &ToolHarness, id: &str) -> Value {
    let list = h.api.get("/api/plugins").await;
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap()
        .clone()
}

async fn has_skill(h: &ToolHarness, name: &str) -> bool {
    h.api.get("/api/skills").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["name"] == name)
}

async fn toggle(h: &ToolHarness, id: &str, enabled: bool) {
    let (status, body) = h
        .api
        .call(
            Method::PATCH,
            &format!("/api/plugins/{id}"),
            Some(json!({"enabled":enabled})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], enabled);
    assert_eq!(body, record(h, id).await);
}

#[tokio::test]
async fn default_plugins_keep_explicit_choices_across_restart() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let board = record(&h, "board").await;
    assert_eq!(board["defaultEnabled"], true);
    assert_eq!(board["enabled"], true);
    assert_eq!(board["views"], json!(["board"]));
    assert_eq!(record(&h, "web-platform").await["installed"], false);
    toggle(&h, "board", false).await;
    assert!(has_skill(&h, "space-authoring").await);
    toggle(&h, "space", false).await;
    assert!(!has_skill(&h, "space-authoring").await);
    let (status, body) = h.api.call(Method::GET, "/api/spaces", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    toggle(&h, "space", true).await;
    assert!(has_skill(&h, "space-authoring").await);
    h.api.get("/api/spaces").await;
    toggle(&h, "board", true).await;
    let (status, body) = h.api.call(Method::DELETE, "/api/plugins/board", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.stop().await;
    let h = ToolHarness::start(home.path(), |_| {}).await;
    assert_eq!(record(&h, "board").await["enabled"], false);
    assert_eq!(record(&h, "video").await["enabled"], true);
    toggle(&h, "board", true).await;
    h.stop().await;
}

#[tokio::test]
async fn local_plugin_replacement_preserves_choices_and_rolls_back_on_database_failure() {
    let home = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let path = source.path().join("plugin.json");
    let skill = source.path().join("skills/note-taking");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: note-taking\ndescription: Take notes.\n---\n\nWrite notes.\n",
    )
    .unwrap();
    let write = |id: &str, version: &str| {
        std::fs::write(
            &path,
            json!({"id":id,"name":"Field Notes","version":version,"skills":["note-taking"]})
                .to_string(),
        )
        .unwrap();
    };
    let install = || {
        h.api.call(
            Method::POST,
            "/api/plugins/install",
            Some(json!({"path":source.path()})),
        )
    };
    write("board", "0");
    let (status, body) = install().await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    write("field-notes", "1");
    let (status, body) = install().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["builtIn"], false);
    assert_eq!(body["enabled"], true);
    assert!(has_skill(&h, "note-taking").await);
    toggle(&h, "field-notes", false).await;
    assert!(!has_skill(&h, "note-taking").await);
    write("field-notes", "2");
    let (status, body) = install().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["version"], "2");
    let deployed = home.path().join("plugins/field-notes/plugin.json");
    let before = std::fs::read(&deployed).unwrap();
    // Deferred failure exercises rollback after the filesystem swap.
    sqlx::query("CREATE TABLE plugin_guard (id TEXT REFERENCES installed_plugins(id) DEFERRABLE INITIALLY DEFERRED)")
        .execute(h.state.pool().as_ref()).await.unwrap();
    sqlx::query("CREATE TRIGGER refuse_change AFTER UPDATE ON installed_plugins BEGIN INSERT INTO plugin_guard VALUES ('missing'); END")
        .execute(h.state.pool().as_ref()).await.unwrap();
    write("field-notes", "3");
    let (status, body) = install().await;
    assert!(!status.is_success(), "{body}");
    assert_eq!(std::fs::read(&deployed).unwrap(), before);
    assert_eq!(record(&h, "field-notes").await["version"], "2");
    let (status, body) = h
        .api
        .call(Method::DELETE, "/api/plugins/field-notes", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!deployed.exists());
    h.stop().await;
}
