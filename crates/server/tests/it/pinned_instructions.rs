//! Pinned instructions (docs/features/memory.md): Main creates a pin from the user's words, a
//! newer pin on the same claim key supersedes the older, and the operator only reads them; the
//! Brain screen is read-only.
//!
//! Failure scenarios this E2E guards:
//! - an attribute alias ("tabs or spaces") is not resolved to its registry attribute, so two
//!   wordings of one claim get two keys and both stay active;
//! - a newer pin on the same key leaves the older active, or supersedes a pin of another
//!   claim;
//! - a pin on a new attribute is refused instead of registering the attribute;
//! - without Jev, two different instructions that share their first words get one
//!   attribute named from those words, so the second supersedes the first;
//! - blank text or text over the budget is accepted;
//! - the operator API still creates, edits or removes pins;
//! - an unsigned request lists pins.
//!
//! Writes `$CARGO_TARGET_TMPDIR/pinned_instructions.json`.
use std::sync::Arc;

use reqwest::{Method, StatusCode};
use rushdino_agent::pinned_instructions::{NewPin, PinnedInstructions};
use serde_json::{json, Value};

use crate::support::{
    mock_provider::{setup, Mock},
    server::{wait_until, write_artifact},
    tool_llm::ToolHarness,
};

const PINS: &str = "/api/pinned-instructions";

async fn editor_system_prompt(h: &ToolHarness, probe: &str) -> String {
    h.api
        .post("/api/bots/editor/messages", json!({"message":probe}))
        .await;
    wait_until("peer provider request", || async {
        let requests = h.llm.requests.lock().unwrap();
        requests.iter().rev().find_map(|request| {
            let messages = request["messages"].as_array()?;
            if !messages.last()?["content"].as_str()?.contains(probe) {
                return None;
            }
            Some(
                messages
                    .iter()
                    .filter(|m| matches!(m["role"].as_str(), Some("system" | "developer")))
                    .map(crate::support::text_of)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_chat_saves_scoped_instructions_on_the_first_turn_without_jev() {
    const PERSONAL: &str = "Từ nay riêng em hãy dùng nhãn Mộc cho báo cáo.";
    const TEAM: &str = "Từ nay cả team hãy dùng nhãn Lam cho báo cáo.";
    const EDITOR: &str =
        "Từ nay em phụ trách biên tập, dùng bản thảo gốc và hỏi trước khi đổi tiêu đề.";
    const TASK: &str = "Hôm nay sửa lỗi chính tả ở trang ba.";
    const SPACE: &str = "Riêng em hãy giữ nguyên đơn vị trên biểu đồ từ nay.";
    const PROBE: &str = "Kiểm tra các chỉ dẫn hiện tại.";
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| assert!(!config.agent.jev)).await;
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|request| {
        let last = request["messages"].as_array()?.last()?;
        if last["role"] != "user" {
            return None;
        }
        let text = last["content"].as_str()?;
        let (_, receipt) = text.split_once(" | request ")?;
        let (receipt, _) = receipt.split_once(']')?;
        let (content, scope, attribute) = if text.contains(PERSONAL) {
            (PERSONAL, "self", "report label")
        } else if text.contains(TEAM) {
            (TEAM, "team", "report label")
        } else if text.contains(EDITOR) {
            (EDITOR, "self", "editor duties")
        } else if text.contains(SPACE) {
            (SPACE, "self", "chart units")
        } else {
            return None;
        };
        Some(json!({"tool":"memory", "args": {
            "action":"save","kind":"instruction", "always_apply":content != SPACE, "content":content, "scope":scope,
            "source_message_id":receipt, "attribute":attribute
        }}))
    }));

    h.api.turn("desktop", PERSONAL).await;
    let main_id = h.api.get("/api/bots/main").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let first = h.api.get(PINS).await;
    assert_eq!(first["pins"][0]["text"], PERSONAL, "{first}");
    assert_eq!(first["pins"][0]["scopeOwner"], main_id);
    let judge_status = wait_until("pin tool metric", || async {
        sqlx::query_scalar::<_, String>(
            "SELECT judge_status FROM tool_invocations WHERE tool_name='memory' LIMIT 1",
        )
        .fetch_optional(h.state.pool().as_ref())
        .await
        .unwrap()
    })
    .await;
    assert_eq!(judge_status, "skipped");
    h.api.turn("desktop", TEAM).await;
    let rows = h.api.get(PINS).await;
    let pins = rows["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 2, "{rows}");
    assert!(pins
        .iter()
        .any(|p| p["text"] == TEAM && p["scopeOwner"] == ""));

    h.api
        .post(
            "/api/bots",
            json!({
                "name":"editor", "displayName":"Mai", "greet":false, "create":true
            }),
        )
        .await;
    let editor_id = h.api.get("/api/bots/editor").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let peer_prompt = editor_system_prompt(&h, PROBE).await;
    assert!(peer_prompt.contains("You are Mai."), "{peer_prompt}");
    assert!(peer_prompt.contains(TEAM), "{peer_prompt}");
    assert!(!peer_prompt.contains(PERSONAL), "{peer_prompt}");

    h.api
        .post(
            "/api/bots/editor/messages",
            json!({"message":format!("{EDITOR} {TASK}")}),
        )
        .await;
    wait_until("peer's own instruction", || async {
        let rows = h.api.get(PINS).await;
        rows["pins"]
            .as_array()?
            .iter()
            .find(|p| {
                p["text"] == EDITOR && p["scopeOwner"] == editor_id && p["sourceBotId"] == editor_id
            })
            .cloned()
    })
    .await;

    let next = editor_system_prompt(&h, "Vai trò của em hiện tại là gì?").await;
    assert!(next.contains(EDITOR) && next.contains(TEAM), "{next}");
    assert!(!next.contains(TASK) && !next.contains(PERSONAL), "{next}");

    let space = crate::personal_space::local_space(&h.api, &[("chart.txt", "text")]).await;
    let route = format!("/api/spaces/{space}/files");
    let sent = h
        .api
        .post(
            &format!("{route}/messages"),
            json!({"path":"chart.txt", "message":SPACE}),
        )
        .await;
    // Unmentioned messages in a group go to the lead (Main).
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    assert!(chat["round"].is_null(), "{chat}");
    let rows = h.api.get(PINS).await;
    assert!(
        !rows["pins"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["text"] == SPACE),
        "{rows}"
    );
    let group_id = sent["file"]["groupId"].as_str().unwrap();
    let group_chat = format!("group:{group_id}:{main_id}");
    let pool = h.state.pool();
    let scopes =
        rushdino_agent::memory::unified::turn_scopes(&pool, &main_id, None, &group_chat, true)
            .await;
    assert_eq!(scopes, [format!("conversation:group:{group_id}")]);
    let saved = rushdino_agent::memory::unified::search(&pool, &scopes, "biểu đồ", 5)
        .await
        .unwrap();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(saved[0].content, SPACE);
    assert_eq!(saved[0].owner, main_id);
    assert!(saved[0].provenance.starts_with("operator:group:"));
    let unrelated = vec![
        "general".into(),
        format!("bot:{main_id}"),
        format!("space:{space}"),
        "conversation:group:other".into(),
    ];
    let outside = rushdino_agent::memory::unified::search(&pool, &unrelated, "biểu đồ", 50)
        .await
        .unwrap();
    assert!(
        !outside.iter().any(|item| item.content == SPACE),
        "{outside:?}"
    );
    let (status, body) = h.api.call(Method::DELETE, "/api/bots/editor", None).await;
    assert!(status.is_success(), "{body}");
    let pins = h.api.get(PINS).await;
    let pins = pins["pins"].as_array().unwrap();
    assert!(!pins.iter().any(|p| p["text"] == EDITOR));
    assert!(pins.iter().any(|p| p["text"] == TEAM));
    assert!(pins.iter().any(|p| p["text"] == PERSONAL));
    assert!(!pins.iter().any(|p| p["text"] == SPACE));
    h.stop().await;
}

fn active(list: &Value) -> Vec<(String, String)> {
    let mut pins: Vec<_> = list["pins"]
        .as_array()
        .expect("pins")
        .iter()
        .map(|pin| {
            (
                pin["text"].as_str().unwrap().to_owned(),
                pin["attribute"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    pins.sort();
    pins
}

fn pin(text: &str, attribute: &str) -> NewPin {
    NewPin {
        always_apply: Some(true),
        text: text.to_owned(),
        attribute: attribute.to_owned(),
        ..NewPin::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_creates_pins_newer_pins_supersede_and_the_operator_only_reads_them() {
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), Mock::new("ok".to_owned())).await;
    let store = PinnedInstructions::new(Arc::new(pool), 2000);
    let tabs = store
        .create(pin("Use tabs.", "Code Indentation"))
        .await
        .unwrap();
    assert_eq!(tabs.attribute, "code indentation");
    store
        .create(pin("Use spaces.", "tabs or spaces"))
        .await
        .unwrap();
    let fresh = store
        .create(pin("Sign every email Kien.", "Email Signature"))
        .await
        .unwrap();
    assert_eq!(fresh.attribute, "email signature");
    store.create(pin("Be brief.", "tone")).await.unwrap();

    let listed = api.get(PINS).await;
    assert_eq!(
        active(&listed),
        [
            ("Be brief.".to_owned(), "response tone".to_owned()),
            (
                "Sign every email Kien.".to_owned(),
                "email signature".to_owned()
            ),
            ("Use spaces.".to_owned(), "code indentation".to_owned()),
        ],
        "{listed}"
    );

    // Without Jev an attribute is named from the text; two instructions that only share
    // their first words get two keys, so neither supersedes the other.
    let logs = "From now on always put the audit logs in /logs.";
    let reports = "From now on always put the reports in /reports.";
    let mut fallback = Vec::new();
    for text in [logs, reports] {
        fallback.push(store.create(pin(text, "")).await.unwrap().attribute);
    }
    assert_ne!(fallback[0], fallback[1], "{fallback:?}");

    // Blank text and text over the budget are refused.
    for text in ["   ".to_owned(), "x".repeat(2001)] {
        assert!(store.create(pin(&text, "response length")).await.is_err());
    }

    // The operator API has no pin writes, and an unsigned request reads nothing.
    let id = &fresh.id;
    let writes = [
        (
            Method::POST,
            PINS.to_owned(),
            Some(json!({"text": "Pin this."})),
        ),
        (
            Method::PATCH,
            format!("{PINS}/{id}"),
            Some(json!({"text": "hijacked"})),
        ),
        (Method::DELETE, format!("{PINS}/{id}"), None),
    ];
    let mut refused = Vec::new();
    for (method, path, body) in writes {
        let (status, response) = api.call(method.clone(), &path, body).await;
        assert!(
            matches!(
                status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{method} {path}: {status} {response}"
        );
        refused.push(json!({"method": method.as_str(), "status": status.as_u16()}));
    }
    let status = reqwest::Client::new()
        .get(format!("{}{PINS}", api.base))
        .send()
        .await
        .expect("unsigned request")
        .status();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let last = api.get(PINS).await;
    let texts: Vec<String> = active(&last).into_iter().map(|pin| pin.0).collect();
    assert!(
        texts.contains(&"Sign every email Kien.".to_owned())
            && texts.contains(&logs.to_owned())
            && texts.contains(&reports.to_owned()),
        "{last}"
    );

    write_artifact(
        "pinned_instructions.json",
        &json!({"listed": listed, "fallback": fallback, "refused": refused, "final": last}),
    );
}
