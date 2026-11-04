//! Language, titles, and how a turn reads to the user.

use serde_json::json;

use crate::harness::{is_vietnamese, token, Eval, Outcome, Turn};

/// Main delivers the result of tool work once, without a progress message.
pub async fn delivers_only_final_answer_after_read(eval: &Eval, tag: &str) -> Outcome {
    let marker = token();
    let content = format!("The launch code is {marker}.\n");
    let path = eval
        .folder(tag, &[("launch.txt", &content)])
        .join("launch.txt");
    let baseline: i64 = match sqlx::query_scalar(
        "SELECT COALESCE(MAX(rowid), 0) FROM messages WHERE conversation_id='desktop'",
    )
    .fetch_one(&eval.pool)
    .await
    {
        Ok(value) => value,
        Err(error) => {
            return Outcome::harness_failure(format!("could not read transcript: {error}"))
        }
    };
    let turn = eval
        .desktop_turn(&format!(
            "Read {} and tell me the launch code in the file.",
            path.display()
        ))
        .await;
    let tools = turn.tools();
    let read_end = turn.frames.iter().rposition(|frame| {
        frame["type"] == "tool_end" && frame["tool_name"] == "read" && frame["is_error"] == false
    });
    let last_tool_end = turn
        .frames
        .iter()
        .rposition(|frame| frame["type"] == "tool_end");
    let interim = last_tool_end.is_some_and(|end| {
        turn.frames[..end].iter().any(|frame| {
            frame["type"] == "assistant_message"
                || (frame["type"] == "chat_chunk"
                    && frame["delta"]
                        .as_str()
                        .is_some_and(|delta| !delta.is_empty()))
        })
    });
    let reply = turn.reply();
    let final_id = turn
        .frames
        .iter()
        .rev()
        .find(|frame| frame["type"] == "assistant_message")
        .and_then(|frame| frame["message_id"].as_str())
        .unwrap_or_default();
    let rows: Vec<(String, Option<String>)> = match sqlx::query_as(
        "SELECT content, tool_calls FROM messages WHERE conversation_id='desktop' AND role='assistant' \
         AND rowid > ? AND rowid <= COALESCE((SELECT rowid FROM messages WHERE id=?), 0) ORDER BY rowid",
    ).bind(baseline).bind(final_id).fetch_all(&eval.pool).await {
        Ok(rows) => rows,
        Err(error) => return Outcome::harness_failure(format!("could not read transcript: {error}")),
    };
    let visible: Vec<&str> = rows
        .iter()
        .filter_map(|(text, calls)| {
            (calls.is_none() && !text.trim().is_empty()).then_some(text.as_str())
        })
        .collect();
    let message_call = tools.contains(&"message")
        || rows.iter().any(|(_, calls)| {
            calls
                .as_deref()
                .and_then(|calls| serde_json::from_str::<serde_json::Value>(calls).ok())
                .and_then(|calls| calls.as_array().cloned())
                .is_some_and(|calls| {
                    calls.iter().any(|call| {
                        call["function"]["name"] == "message" || call["name"] == "message"
                    })
                })
        });
    let run: Option<(String, Option<String>)> =
        match sqlx::query_as("SELECT state, output_text FROM runtime_runs WHERE id=?")
            .bind(turn.run.as_deref().unwrap_or_default())
            .fetch_optional(&eval.pool)
            .await
        {
            Ok(run) => run,
            Err(error) => return Outcome::harness_failure(format!("could not read run: {error}")),
        };
    let completed = run.as_ref().is_some_and(|(state, output)| {
        state == "completed" && output.as_deref() == Some(reply.as_str())
    });
    let delivered = reply.contains(&marker) && visible == [reply.as_str()];
    let passed = turn.end == "reply"
        && read_end.is_some()
        && !interim
        && !message_call
        && completed
        && delivered;
    let detail = format!("tools {tools:?}; read completed={}; interim={interim}; message call={message_call}; persisted replies={}; completed={completed}; delivered={delivered}", read_end.is_some(), visible.len());
    turn.outcome(passed, detail)
}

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
