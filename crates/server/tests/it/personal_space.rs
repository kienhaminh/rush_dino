//! One logical Space. The desktop sends metadata, never the backing folder.
use crate::support::{signed::Signed, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use serde_json::json;

pub(crate) async fn local_space(api: &Signed, paths: &[(&str, &str)]) -> String {
    let root = api
        .send(Method::PUT, "/api/spaces/personal", json!({}))
        .await;
    let id = root["id"].as_str().unwrap();
    let entries: Vec<_> = paths
        .iter()
        .map(|(path, kind)| {
            json!({
                "id":uuid::Uuid::new_v4(),"path":path,"kind":kind,
                "size":7,"modifiedAt":"2026-01-01T00:00:00Z"
            })
        })
        .collect();
    api.post(
        &format!("/api/spaces/{id}/local"),
        json!({
            "action":"link","deviceName":"Desktop","token":uuid::Uuid::new_v4(),"entries":entries
        }),
    )
    .await;
    id.into()
}

#[tokio::test]
async fn one_metadata_only_space_refuses_backend_storage() {
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let id = local_space(
        &h.api,
        &[("Research", "folder"), ("Research/Brief.md", "doc")],
    )
    .await;
    let root = format!("/api/spaces/{id}");
    let (status, reopened) = h.api.call(Method::PUT, "/api/spaces/personal", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reopened["id"], id);
    assert_eq!(reopened["managed"], false);
    let all = h.api.get("/api/spaces").await;
    assert_eq!(all["items"], json!([reopened]));
    let tree = h.api.get(&format!("{root}/tree")).await;
    assert!(tree["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["path"] == "Research/Brief.md"));
    for (method, url, body) in [
        (Method::POST, "/api/spaces".into(), json!({"name":"Second"})),
        (
            Method::POST,
            "/api/spaces".into(),
            json!({"path":home.path()}),
        ),
        (
            Method::POST,
            format!("{root}/folders"),
            json!({"name":"Drafts"}),
        ),
        (
            Method::POST,
            format!("{root}/files"),
            json!({"name":"Draft","kind":"doc"}),
        ),
        (
            Method::PUT,
            format!("{root}/file"),
            json!({"path":"test.md","content":"test"}),
        ),
        (
            Method::POST,
            format!("{root}/import"),
            json!({"sources":[home.path()]}),
        ),
    ] {
        let (status, _) = h.api.call(method, &url, Some(body)).await;
        assert!(status.is_client_error(), "{url}: {status}");
    }
    assert!(!home.path().join("space-files").exists());
}

#[tokio::test]
async fn direct_links_keep_the_same_file_and_chat_when_products_are_toggled() {
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let toggle = async |id: &str, enabled: bool| {
        let (status, body) = h
            .api
            .call(
                Method::PATCH,
                &format!("/api/plugins/{id}"),
                Some(json!({"enabled":enabled})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    };
    toggle("space", false).await;
    let id = local_space(
        &h.api,
        &[
            ("Draft.md", "doc"),
            ("Render.mp4", "footage"),
            ("Board.canvas", "canvas"),
            ("Deck.slides", "canvas"),
            ("Track.song", "song"),
            ("Edit.rdvideo", "video"),
            ("Brief.PDF", "pdf"),
            ("Table.xlsx", "other"),
        ],
    )
    .await;
    let root = format!("/api/spaces/{id}");
    let (status, _) = h.api.call(Method::GET, &format!("{root}/tree"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (path, plugin) in [
        ("Draft.md", None),
        ("Render.mp4", None),
        ("Board.canvas", Some("design-studio")),
        ("Deck.slides", Some("documents")),
        ("Track.song", Some("music")),
        ("Edit.rdvideo", Some("video")),
        ("Brief.PDF", Some("documents")),
        ("Table.xlsx", Some("documents")),
    ] {
        let url = format!("{root}/files/open");
        let input = json!({"path":path});
        let original = h.api.post(&url, input.clone()).await;
        assert_eq!(original["file"]["path"], path);
        if let Some(plugin) = plugin {
            toggle(plugin, false).await;
            let (status, body) = h.api.call(Method::POST, &url, Some(input.clone())).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path} {body}");
            toggle(plugin, true).await;
        }
        let reopened = h.api.post(&url, input).await;
        for field in ["id", "missionId", "conversationId"] {
            assert!(original["file"][field].is_string());
            assert_eq!(
                original["file"][field], reopened["file"][field],
                "{path} {field}"
            );
        }
    }
    h.stop().await;
}
