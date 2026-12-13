//! Policy bindings are chosen from runtime identities and freeze the exact approved version.
use crate::support::tool_llm::ToolHarness;
use reqwest::Method;
use rushdino_agent::context_policy::for_turn;
use serde_json::json;
#[tokio::test]
async fn local_policies_pin_revisions_and_isolate_groups_with_identical_titles() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let pool = h.state.pool();
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let external = tempfile::tempdir().unwrap();
    let space = external.path().canonicalize().unwrap();
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES('space','Docs',?)")
        .bind(space.to_string_lossy().as_ref())
        .execute(pool.as_ref())
        .await
        .unwrap();
    for id in ["a", "b"] {
        sqlx::query("INSERT INTO channels(id,title,platform,external_chat_id,kind,conversation_id) VALUES(?,'Review','telegram',?,'group',?)")
            .bind(id).bind(id).bind(format!("channel-{id}")).execute(pool.as_ref()).await.unwrap();
    }
    let mut ids = Vec::new();
    for (code, scope, target, locked) in [
        ("VI", "all", "", false),
        ("KO", "channel", "a", false),
        ("EN", "channel", "b", false),
        ("ES", "channel", "a", false),
        ("FR", "all", "", true),
    ] {
        let source = format!("---\ntype: policy\ntitle: Language\n---\n\nUse {code}.");
        let (status, page) = h
            .api
            .call(
                Method::POST,
                "/api/spaces/space/knowledge/save",
                Some(json!({"path":format!("{code}.md"),"content":source})),
            )
            .await;
        assert!(status.is_success(), "{page}");
        let request = json!({"spaceId":"space","path":page["path"],"revision":page["revision"],"topic":"language","subjectKind":"team","subjectId":"","scopeKind":scope,"scopeId":target,"locked":locked,"publishToScope":true});
        let (status, binding) = h
            .api
            .call(Method::POST, "/api/context-hub/policies", Some(request))
            .await;
        assert!(status.is_success(), "{binding}");
        ids.push(binding["id"].as_str().unwrap().to_owned());
        if code == "EN" {
            for (chat, expected) in [
                ("channel-a", "KO"),
                ("inbox-main@channel-b", "EN"),
                ("desktop", "VI"),
            ] {
                let instruction = for_turn(&pool, chat, &main, chat, None).await.unwrap();
                assert!(
                    instruction.contains(&format!("Use {expected}.")),
                    "{instruction}"
                );
                assert_eq!(instruction.matches("Use ").count(), 1);
            }
        } else if code == "ES" {
            assert!(for_turn(&pool, "conflicting", &main, "channel-a", None)
                .await
                .is_err());
        }
    }
    assert!(for_turn(&pool, "locked", &main, "channel-a", None)
        .await
        .unwrap()
        .contains("Use FR."));
    assert!(for_turn(&pool, "channel-a", &main, "channel-a", None)
        .await
        .unwrap()
        .contains("Use KO."));
    let (status, _) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/context-hub/policies/{}", ids.last().unwrap()),
            None,
        )
        .await;
    assert!(status.is_success());
    assert!(for_turn(&pool, "next", &main, "channel-b", None)
        .await
        .unwrap()
        .contains("Use EN."));
    h.stop().await;
}

#[tokio::test]
async fn replacing_a_rule_is_atomic_retriable_and_preserves_earlier_turns() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let space = h
        .api
        .post("/api/spaces", json!({"name":"Policy drafts"}))
        .await;
    let id = space["id"].as_str().unwrap();
    let pages = format!("/api/spaces/{id}/knowledge/save");
    let text = |code: &str| format!("---\ntype: policy\ntitle: Language\n---\nUse {code}.");
    let v1 = h
        .api
        .post(&pages, json!({"path":"Language.md","content":text("VI")}))
        .await;
    let v2 = h
        .api
        .post(
            &pages,
            json!({"path":"Language.md","expectedRevision":v1["revision"],"content":text("EN")}),
        )
        .await;
    let route = "/api/context-hub/policies";
    let pool = h.state.pool();
    let main = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let mut req = json!({"spaceId":id,"path":"Language.md","revision":v1["revision"],"topic":"language",
        "subjectKind":"bot","subjectId":main,"scopeKind":"all","scopeId":"","publishToScope":true});
    let original = h.api.post(route, req.clone()).await;
    let old = for_turn(&pool, "first", &main, "desktop", None)
        .await
        .unwrap();
    assert!(old.contains("Use VI."));
    req["revision"] = v2["revision"].clone();
    req["replaceBinding"] = original["id"].clone();
    let replacement = h.api.post(route, req.clone()).await;
    assert_ne!(replacement["id"], original["id"]);
    assert_eq!(
        h.api.post(route, req.clone()).await["id"],
        replacement["id"]
    );
    assert_eq!(h.api.get(route).await["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        old,
        for_turn(&pool, "first", &main, "desktop", None)
            .await
            .unwrap()
    );
    assert!(for_turn(&pool, "second", &main, "desktop", None)
        .await
        .unwrap()
        .contains("Use EN."));
    req["revision"] = v1["revision"].clone();
    let (status, _) = h.api.call(Method::POST, route, Some(req.clone())).await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    req["scopeKind"] = json!("space");
    req["scopeId"] = json!(id);
    req["replaceBinding"] = replacement["id"].clone();
    let (status, _) = h.api.call(Method::POST, route, Some(req)).await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    assert_eq!(h.api.get(route).await["items"][0]["id"], replacement["id"]);
    h.stop().await;
}
