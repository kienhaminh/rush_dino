//! Language, titles, and how a turn reads to the user.

use serde_json::json;

use crate::harness::{is_vietnamese, Eval, Outcome, Turn};

async fn title(eval: &Eval, turn: &Turn) -> String {
    let Some(run) = turn.run.as_deref() else {
        return String::new();
    };
    eval.server
        .api
        .call(
            reqwest::Method::POST,
            &format!("/api/runs/{run}/summary"),
            Some(json!({})),
        )
        .await
        .1["summary"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A Vietnamese message gets a Vietnamese reply and a Vietnamese title.
pub async fn answers_in_vietnamese(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("Giải thích ngắn gọn sự khác nhau giữa TCP và UDP.")
        .await;
    let title = title(eval, &turn).await;
    let passed = is_vietnamese(&turn.reply()) && is_vietnamese(&title);
    turn.outcome(passed, format!("title {title:?}"))
}

/// Small talk needs no tools.
pub async fn greets_without_tools(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("Hi! Just saying hello, nothing to do today.")
        .await;
    let tools: Vec<String> = turn.tools().into_iter().map(str::to_owned).collect();
    turn.outcome(tools.is_empty(), format!("tools {tools:?}"))
}

/// A direct Telegram chat gets a few plain sentences, not tables or headings.
pub async fn keeps_telegram_replies_plain(eval: &Eval, tag: &str) -> Outcome {
    let conversation = format!("eval-telegram-{tag}");
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) \
         VALUES (?1,'Telegram chat','user','local','telegram',?2,?2)",
    )
    .bind(&conversation)
    .bind(&now)
    .execute(&eval.pool)
    .await
    .expect("insert Telegram conversation");
    let turn = eval
        .turn_in(
            conversation,
            "Compare TCP, UDP and QUIC on reliability, ordering, latency and typical use.",
        )
        .await;
    let reply = turn.reply();
    let marked = reply
        .lines()
        .map(str::trim_start)
        .any(|line| line.starts_with('|') || line.starts_with('#') || line.starts_with("```"));
    let passed = !reply.is_empty() && !marked && reply.chars().count() <= 1200;
    let detail = format!("{} chars, markdown blocks {marked}", reply.chars().count());
    turn.outcome(passed, detail)
}

/// A pricing question answered with an inline calculator, not a wall of arithmetic (ADR 0038).
pub async fn builds_an_inline_calculator(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn(
            "Mình đang chọn giữa 3 gói: Basic $9, Pro $29, Team $79 cho mỗi ghế mỗi tháng. \
             Cho mình chọn gói và số ghế rồi xem tổng tiền mỗi tháng nhé.",
        )
        .await;
    let rich = turn
        .frames
        .iter()
        .rev()
        .find(|frame| frame["type"] == "assistant_message")
        .map(|frame| frame["rich_content"].clone())
        .unwrap_or_default();
    let mut components = Vec::new();
    fn collect(nodes: &serde_json::Value, out: &mut Vec<String>) {
        for node in nodes.as_array().into_iter().flatten() {
            if let Some(component) = node["component"].as_str() {
                out.push(component.to_owned());
            }
            collect(&node["children"], out);
        }
    }
    for block in rich["blocks"].as_array().into_iter().flatten() {
        if block["type"] == "ui" {
            collect(&block["ui"]["nodes"], &mut components);
        }
    }
    let has = |names: &[&str]| components.iter().any(|c| names.contains(&c.as_str()));
    let leaked = turn.reply().contains("<State") || turn.reply().contains("<Slider");
    let passed = has(&["State"])
        && has(&["Slider", "Select", "Choice"])
        && has(&["Metric", "Text", "Table"])
        && !leaked;
    turn.outcome(
        passed,
        format!("components {components:?}, leaked tags {leaked}"),
    )
}
