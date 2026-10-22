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

/// A long desktop answer is laid out as markdown the chat can render: sections
/// under headings and a table that starts on its own line.
pub async fn lays_out_long_desktop_replies(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .desktop_turn(
            "Compare TCP, UDP and QUIC in depth: reliability, ordering, latency, \
             head-of-line blocking and typical use. I want the full breakdown.",
        )
        .await;
    let markdown = turn
        .frames
        .iter()
        .rev()
        .find(|frame| frame["type"] == "assistant_message")
        .and_then(|frame| frame["rich_content"]["blocks"].as_array())
        .map(|blocks| {
            blocks
                .iter()
                .filter(|block| block["type"] == "formatted_text")
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_else(|| turn.reply());
    let lines: Vec<&str> = markdown.lines().map(str::trim).collect();
    let is_delimiter =
        |line: &str| line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
    let tables: Vec<usize> = (1..lines.len())
        .filter(|&i| is_delimiter(lines[i]) && lines[i - 1].contains('|'))
        .map(|i| i - 1)
        .collect();
    // A header row starts with its pipe, after a blank line or a heading, and
    // the table ends at a blank line rather than running into the next text.
    let tables_clear = !tables.is_empty()
        && tables.iter().all(|&header| {
            let end = lines[header + 2..]
                .iter()
                .position(|line| !line.starts_with('|'))
                .map(|offset| header + 2 + offset);
            lines[header].starts_with('|')
                && (header == 0
                    || lines[header - 1].is_empty()
                    || lines[header - 1].starts_with('#'))
                && end.is_none_or(|end| lines[end].is_empty())
        });
    let headings = lines
        .iter()
        .filter(|line| line.starts_with("## ") || line.starts_with("### "))
        .count();
    let passed = tables_clear && headings >= 2 && markdown.contains("\n\n");
    let detail = format!(
        "{} tables, clear {tables_clear}, {headings} headings",
        tables.len()
    );
    turn.outcome(passed, detail)
}
