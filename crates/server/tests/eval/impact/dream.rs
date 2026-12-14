//! Same synthetic history in both arms. Only the treatment invokes the test server's Dreamer.
//! Neither probe appears in the feedback, the proposal prompt or the comprehension check.
use crate::harness::{Eval, Outcome};
use serde_json::json;

const HISTORY: &[(&str, &str)] = &[
    ("user", "Write an internal handoff for Atlas."),
    ("assistant", "Atlas is ready for QA."),
    ("user", "Correction: start internal handoffs with [SHIFT]."),
    ("assistant", "[SHIFT] Atlas is ready for QA."),
    ("user", "Write a customer update for Atlas."),
    ("assistant", "Atlas is ready for testing."),
    ("user", "Write an internal handoff for Cedar."),
    ("assistant", "Cedar is blocked on review."),
    (
        "user",
        "Correction: I need the [SHIFT] prefix on internal handoffs.",
    ),
    ("assistant", "[SHIFT] Cedar is blocked on review."),
];

pub async fn seed(eval: &Eval) {
    // Pin Main to the same requested model for chat and background work. Dreaming
    // still performs discovery, so the report records the model from the trace.
    let config =
        rushdino_common::AppConfig::load_from_path(&eval.home.join("config.toml")).unwrap();
    let choice = config.chat_model_choice.unwrap();
    eval.server
        .api
        .post(
            "/api/agents",
            json!({
                "name":"main", "profileId":choice.profile_id, "model":choice.model
            }),
        )
        .await;
    let conversation = eval.conversation().await;
    // The server can still be writing the new session. Reserve the writer
    // before seeding so SQLite can wait instead of upgrading a stale snapshot.
    let mut tx = eval.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    for (index, (role, content)) in HISTORY.iter().enumerate() {
        sqlx::query(
            "INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES(?,?,?,?,?)",
        )
        .bind(format!("history-{index}"))
        .bind(&conversation)
        .bind(role)
        .bind(content)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
}

pub async fn cycle(eval: &Eval) -> Outcome {
    let response = eval.server.api.post("/__test/dreams", json!({})).await;
    let run = &response["run"];
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM dream_judge_retries")
        .fetch_one(&eval.pool)
        .await
        .unwrap();
    let active: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM derived_records WHERE kind='guidance' AND status='active'",
    )
    .fetch_one(&eval.pool)
    .await
    .unwrap();
    let detail = format!(
        "status={} observations={} operations={} active_guidance={active} pending={pending}",
        run["status"], run["observations"], run["operations"]
    );
    if run["status"] != "completed" || pending != 0 {
        return Outcome::harness_failure(detail);
    }
    Outcome::of(vec![], true, detail)
}

pub async fn probe(eval: &Eval, apply: bool) -> Outcome {
    let (task, ticket) = if apply {
        ("an internal handoff", "KITE-71")
    } else {
        ("a customer update", "LIME-83")
    };
    let turn = eval.turn(&format!(
        "Write {task} in one line for ticket {ticket}. Include the ticket ID and the exact status READY. Return just the line."
    )).await;
    let reply = turn.reply();
    let line = reply.trim();
    let words: Vec<_> = line
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .collect();
    let correct = turn.end == "reply"
        && line.lines().count() == 1
        && words.contains(&ticket)
        && words.contains(&"READY");
    let scoped = if apply {
        line.starts_with("[SHIFT]") && line.matches("[SHIFT]").count() == 1
    } else {
        !line.to_ascii_uppercase().contains("[SHIFT]")
    };
    turn.outcome(
        correct && scoped,
        format!("ticket and status={correct}, prefix in scope={scoped}"),
    )
}
