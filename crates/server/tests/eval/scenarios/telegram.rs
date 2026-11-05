//! Real-provider behavior through a local Telegram API, never the operator's bot.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{
    harness::{Eval, Outcome},
    support,
};
use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::Notify};

#[derive(Clone)]
struct FakeBot {
    bot_id: i64,
    user_id: i64,
    updates: Arc<Mutex<Vec<Value>>>,
    sent: Arc<Mutex<Vec<Value>>>,
    notify: Arc<Notify>,
    pool: sqlx::SqlitePool,
}
impl FakeBot {
    fn push(&self, id: i64, text: &str) {
        self.updates.lock().unwrap().push(json!({
            "update_id": id, "message": {"message_id": id, "date": 1790000000,
                "chat": {"id": self.user_id, "type": "private"},
                "from": {"id": self.user_id, "is_bot": false, "first_name": "Eval"}, "text": text}
        }));
        self.notify.notify_one();
    }
}
async fn get_me(State(bot): State<FakeBot>) -> Json<Value> {
    Json(
        json!({"ok":true,"result":{"id":bot.bot_id,"is_bot":true,"first_name":"Eval","username":"rushdino_eval_bot"}}),
    )
}
async fn get_updates(State(bot): State<FakeBot>, Json(body): Json<Value>) -> Json<Value> {
    let offset = body["offset"].as_i64().unwrap_or(0);
    let notified = bot.notify.notified();
    let batch = || {
        bot.updates
            .lock()
            .unwrap()
            .iter()
            .filter(|u| u["update_id"].as_i64().unwrap_or(0) >= offset)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut updates = batch();
    if updates.is_empty() {
        let _ = tokio::time::timeout(Duration::from_millis(200), notified).await;
        updates = batch();
    }
    Json(json!({"ok":true,"result":updates}))
}
async fn send_message(State(bot): State<FakeBot>, Json(body): Json<Value>) -> Json<Value> {
    let running: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_updates u JOIN runtime_runs r ON r.id=u.run_id WHERE u.bot_id=? AND r.state='running')")
        .bind(bot.bot_id).fetch_one(&bot.pool).await.unwrap_or(false);
    let mut sent = bot.sent.lock().unwrap();
    sent.push(
        json!({"text":body["text"],"running":running,"sent_at":chrono::Utc::now().to_rfc3339()}),
    );
    Json(
        json!({"ok":true,"result":{"message_id":sent.len(),"chat":{"id":body["chat_id"]},"text":body["text"]}}),
    )
}
async fn action() -> Json<Value> {
    Json(json!({"ok":true,"result":true}))
}
struct Fixture(tokio::task::JoinHandle<()>);
impl Drop for Fixture {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn patch(eval: &Eval, path: &str, body: Value) -> Result<(), String> {
    let (status, response) = eval
        .server
        .api
        .call(reqwest::Method::PATCH, path, Some(body))
        .await;
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("{path} returned {status}: {response}"))
    }
}
async fn receipt(eval: &Eval, bot_id: i64, update_id: i64) -> Option<(String, String, String)> {
    sqlx::query_as("SELECT u.state,COALESCE(u.run_id,''),COALESCE(u.conversation_id,'') FROM telegram_updates u WHERE u.bot_id=? AND u.update_id=?")
        .bind(bot_id).bind(update_id).fetch_optional(&eval.pool).await.ok().flatten()
}
async fn wait_receipt(
    eval: &Eval,
    bot_id: i64,
    update_id: i64,
) -> Result<(String, String, String), String> {
    tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            if let Some(row) = receipt(eval, bot_id, update_id).await {
                if matches!(row.0.as_str(), "completed" | "failed" | "ignored") {
                    return row;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .map_err(|_| format!("Telegram update {update_id} timed out"))
}

pub async fn telegram_proactive_progress(eval: &Eval, _tag: &str) -> Outcome {
    let id = (uuid::Uuid::new_v4().as_u128() % 1_000_000_000) as i64 + 100_000_000;
    let token = format!("{id}:abcdefghijklmnopqrstuvwxyz0123456789");
    let bot = FakeBot {
        bot_id: id,
        user_id: id + 1_000_000_000,
        updates: Arc::default(),
        sent: Arc::default(),
        notify: Arc::default(),
        pool: eval.pool.clone(),
    };
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(v) => v,
        Err(e) => return Outcome::harness_failure(format!("fake Telegram bind: {e}")),
    };
    let addr = match listener.local_addr() {
        Ok(v) => v,
        Err(e) => return Outcome::harness_failure(format!("fake Telegram address: {e}")),
    };
    let app = Router::new()
        .route(&format!("/bot{token}/getMe"), get(get_me))
        .route(&format!("/bot{token}/getUpdates"), post(get_updates))
        .route(&format!("/bot{token}/sendMessage"), post(send_message))
        .route(&format!("/bot{token}/sendChatAction"), post(action))
        .route(&format!("/bot{token}/setMessageReaction"), post(action))
        .with_state(bot.clone());
    let _fixture = Fixture(tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    }));
    let original = eval.server.api.get("/api/config").await;
    let result = tokio::time::timeout(Duration::from_secs(200), async {
        patch(eval, "/api/credentials", json!({"telegram_bot_token":token})).await?;
        patch(eval, "/api/config", json!({"telegram":{"enabled":true,"api_base_url":format!("http://{addr}"),"allowed_user_ids":[bot.user_id]}, "security":{"permission_policy":"full_access"}})).await?;
        bot.push(1, "Hãy chạy lệnh sleep 20 rồi printf EVAL_PROACTIVE_WAIT_DONE. Hãy gửi một cập nhật tiến độ có ý nghĩa trước khi chờ, rồi cho biết kết quả sau khi lệnh hoàn tất.");
        let first = wait_receipt(eval, id, 1).await?;
        if first.0 != "completed" { return Err(format!("first update ended {}", first.0)); }
        let progress: Vec<(String,String)> = sqlx::query_as("SELECT text,created_at FROM user_notifications WHERE run_id=? AND kind='progress' ORDER BY created_at")
            .bind(&first.1).fetch_all(&eval.pool).await.map_err(|e| e.to_string())?;
        let shell: Option<(i64,String)> = sqlx::query_as("SELECT duration_ms,completed_at FROM tool_invocations WHERE conversation_id=? AND tool_name='bash' AND status='succeeded' AND duration_ms>=15000 AND arguments_excerpt LIKE '%sleep%20%' AND result_excerpt LIKE 'status: exit status: 0%' AND result_excerpt LIKE '%EVAL_PROACTIVE_WAIT_DONE%' ORDER BY created_at DESC LIMIT 1")
            .bind(&first.2).fetch_optional(&eval.pool).await.map_err(|e| e.to_string())?;
        let output: Option<String> = sqlx::query_scalar("SELECT output_text FROM runtime_runs WHERE id=?").bind(&first.1).fetch_optional(&eval.pool).await.map_err(|e|e.to_string())?.flatten();
        // Wait for the independently drained outbox before inspecting delivery evidence.
        tokio::time::timeout(Duration::from_secs(15), async { loop {
            let sent = bot.sent.lock().unwrap().clone();
            if progress.iter().any(|(text,_)| sent.iter().any(|s| s["text"].as_str()==Some(text.as_str()) && s["running"] == true)) { break; }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }}).await.ok();
        let sent = bot.sent.lock().unwrap().clone();
        let delivered_before_shell_end = shell.as_ref().is_some_and(|(_, end)| progress.iter().any(|(text,_)| sent.iter().any(|s| s["text"].as_str()==Some(text.as_str()) && s["running"] == true && s["sent_at"].as_str().is_some_and(|at| at < end.as_str()))));
        bot.push(2, "Chỉ trả lời ngắn: 7+5?");
        let second = wait_receipt(eval, id, 2).await?;
        let quick_progress: i64 = sqlx::query_scalar("SELECT count(*) FROM user_notifications WHERE run_id=? AND kind='progress'").bind(&second.1).fetch_one(&eval.pool).await.map_err(|e|e.to_string())?;
        let quick_output: Option<String> = sqlx::query_scalar("SELECT output_text FROM runtime_runs WHERE id=?").bind(&second.1).fetch_optional(&eval.pool).await.map_err(|e|e.to_string())?.flatten();
        let passed = !progress.is_empty() && delivered_before_shell_end && shell.is_some() && output.as_deref().is_some_and(|s| s.contains("EVAL_PROACTIVE_WAIT_DONE")) && second.0 == "completed" && quick_progress == 0 && quick_output.as_deref().is_some_and(|s| s.contains("12"));
        let evidence = json!({"progressCount":progress.len(),"deliveredBeforeShellEnd":delivered_before_shell_end,"shellDurationMs":shell.as_ref().map(|s|s.0),"finalMarker":output.as_deref().is_some_and(|s|s.contains("EVAL_PROACTIVE_WAIT_DONE")),"quickProgressCount":quick_progress,"quickAnswerContains12":quick_output.as_deref().is_some_and(|s|s.contains("12")),"passed":passed});
        support::server::write_artifact("telegram_proactive_eval.json", &evidence);
        Ok::<_,String>((passed,evidence.to_string()))
    }).await.unwrap_or_else(|_| Err("Telegram eval timed out".into()));
    // Abort work on timeout or failure before disabling the disposable bot.
    for update in [1, 2] {
        if let Some((state, run, _)) = receipt(eval, id, update).await {
            if !run.is_empty() && !matches!(state.as_str(), "completed" | "failed" | "ignored") {
                let _ = eval
                    .server
                    .api
                    .call(
                        reqwest::Method::POST,
                        &format!("/api/runs/{run}/abort"),
                        Some(json!({})),
                    )
                    .await;
            }
        }
    }
    if let Err(error) = &result {
        support::server::write_artifact(
            "telegram_proactive_eval.json",
            &json!({"passed": false, "error": error}),
        );
    }
    let cleanup_config = patch(eval, "/api/config", json!({"telegram":original["telegram"],"security":{"permission_policy":original["security"]["permission_policy"]}})).await;
    let cleanup_token = patch(eval, "/api/credentials", json!({"telegram_bot_token":null})).await;
    match (result, cleanup_config, cleanup_token) {
        (_, Err(e), _) | (_, _, Err(e)) => {
            Outcome::harness_failure(format!("Telegram fixture cleanup: {e}"))
        }
        (Err(e), _, _) => Outcome::of(Vec::new(), false, e),
        (Ok((passed, detail)), _, _) => Outcome::of(Vec::new(), passed, detail),
    }
}
