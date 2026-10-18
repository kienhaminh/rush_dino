use std::{collections::BTreeMap, sync::Arc, time::Duration};

use serde_json::{json, Value};

use super::StudioActionTool;
use crate::{
    studios::{actions::StudioActionGate, Publish, StudioStore},
    tool_registry::Tool,
    tools::bash::{with_tool_execution_context, RootChat, ToolExecutionContext},
};

struct Fixture {
    _home: tempfile::TempDir,
    store: StudioStore,
    gate: Arc<StudioActionGate>,
    tool: StudioActionTool,
}

async fn fixture() -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = || StudioStore::new(pool.clone(), home.path().to_path_buf());
    let gate = Arc::new(StudioActionGate::with_timeouts(
        Duration::from_secs(5),
        Duration::from_secs(5),
    ));
    let manifest = json!({
        "schema": 1,
        "name": "Music studio",
        "entry": "index.html",
        "actions": [{
            "name": "addTrack",
            "description": "Add a track",
            "input": {"type": "object", "properties": {"name": {"type": "string"}}},
        }],
    });
    store()
        .publish(Publish {
            studio: "music",
            files: BTreeMap::from([
                ("studio.json".to_owned(), manifest.to_string()),
                ("index.html".to_owned(), "x".to_owned()),
            ]),
            delete: Vec::new(),
            author: "operator",
        })
        .await
        .unwrap();
    Fixture {
        tool: StudioActionTool::new(store(), gate.clone()),
        store: store(),
        gate,
        _home: home,
    }
}

fn context(conversation: &str, root: Option<&str>) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: Some(conversation.to_owned()),
        conversation_id: Some(conversation.to_owned()),
        run_id: None,
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: root.map(|conversation_id| RootChat {
            session_id: None,
            conversation_id: conversation_id.to_owned(),
        }),
        parent_context: None,
        ws_event_tx: None,
    }
}

async fn run(
    tool: &StudioActionTool,
    ctx: ToolExecutionContext,
    args: Value,
) -> Result<Value, String> {
    with_tool_execution_context(ctx, tool.execute(args))
        .await
        .map(|out| serde_json::from_str(&out).unwrap())
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn list_shows_actions_state_and_whether_the_studio_is_open() {
    let f = fixture().await;
    let session = f.store.open_session("music", None).await.unwrap();
    f.store
        .publish_state(
            "music",
            &session.conversation_id,
            1,
            json!({"tracks": ["drums"]}),
        )
        .await
        .unwrap();
    let listed = run(
        &f.tool,
        context(&session.conversation_id, None),
        json!({"action": "list"}),
    )
    .await
    .unwrap();
    assert_eq!(listed["studio"], "music");
    assert_eq!(listed["revision"], 1);
    assert_eq!(listed["open"], false);
    assert_eq!(listed["actions"][0]["name"], "addTrack");
    assert_eq!(
        listed["actions"][0]["input"]["properties"]["name"]["type"],
        "string"
    );
    assert_eq!(listed["state"], json!({"tracks": ["drums"]}));
}

#[tokio::test]
async fn call_runs_in_the_open_app_from_a_delegated_agent_too() {
    let f = fixture().await;
    let session = f.store.open_session("music", None).await.unwrap();
    let conversation = session.conversation_id.clone();
    f.gate.poll(&conversation, "page");
    let app = {
        let gate = f.gate.clone();
        let conversation = conversation.clone();
        tokio::spawn(async move {
            loop {
                if let Some(call) = gate.poll(&conversation, "page").pop() {
                    assert_eq!(call.input, json!({"name": "Bass"}));
                    gate.resolve(&conversation, &call.id, Ok(json!({"added": call.name})))
                        .unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let result = run(
        &f.tool,
        context("child-agent-session", Some(&conversation)),
        json!({"action": "call", "name": "addTrack", "input": {"name": "Bass"}}),
    )
    .await
    .unwrap();
    app.await.unwrap();
    assert_eq!(result["result"], json!({"added": "addTrack"}));
}

#[tokio::test]
async fn refuses_outside_a_studio_session_and_undeclared_actions() {
    let f = fixture().await;
    let outside = run(&f.tool, context("desktop", None), json!({"action": "list"}))
        .await
        .unwrap_err();
    assert!(outside.contains("Studio session"), "{outside}");

    let session = f.store.open_session("music", None).await.unwrap();
    f.gate.poll(&session.conversation_id, "page");
    let ctx = || context(&session.conversation_id, None);
    for args in [
        json!({"action": "call", "name": "deleteAll", "input": {}}),
        json!({"action": "call", "name": "addTrack", "input": "Bass"}),
        json!({"action": "call"}),
        json!({"action": "publish"}),
    ] {
        assert!(run(&f.tool, ctx(), args.clone()).await.is_err(), "{args}");
    }
    assert!(
        run(
            &f.tool,
            ctx(),
            json!({"action": "call", "name": "addTrack"})
        )
        .await
        .is_err_and(|e| !e.contains("studio_unavailable")),
        "a missing input is refused before reaching the app"
    );
}

#[tokio::test]
async fn call_while_closed_is_unavailable() {
    let f = fixture().await;
    let session = f.store.open_session("music", None).await.unwrap();
    let closed = run(
        &f.tool,
        context(&session.conversation_id, None),
        json!({"action": "call", "name": "addTrack", "input": {}}),
    )
    .await
    .unwrap_err();
    assert!(closed.contains("studio_unavailable"), "{closed}");
}
