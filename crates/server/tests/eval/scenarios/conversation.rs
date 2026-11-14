//! Language, titles, and how a turn reads to the user.

use serde_json::json;

use crate::harness::{is_vietnamese, token, Eval, Outcome, Turn};

/// A read result reaches the operator once; progress may precede it.
pub async fn delivers_read_results_without_duplicate_bubbles(eval: &Eval, tag: &str) -> Outcome {
    let marker = token();
    let content = format!("The launch code is {marker}.\n");
    let path = eval
        .folder(tag, &[("launch.txt", &content)])
        .join("launch.txt");
    let baseline = eval.server.api.get("/api/conversations/desktop").await;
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
    let detail = eval.server.api.get("/api/conversations/desktop").await;
    let Some(messages) = detail["messages"].as_array() else {
        return Outcome::harness_failure("conversation has no display transcript".to_owned());
    };
    let visible: Vec<&serde_json::Value> = messages
        .iter()
        .filter(|message| {
            message["role"] == "assistant"
                && message["tool_calls"].is_null()
                && baseline["messages"]
                    .as_array()
                    .is_none_or(|before| !before.iter().any(|old| old["id"] == message["id"]))
        })
        .collect();
    let delivered = visible
        .iter()
        .filter(|message| {
            message["content"]
                .as_str()
                .is_some_and(|text| text.contains(&marker))
        })
        .count()
        == 1;
    let run = eval
        .server
        .api
        .get(&format!(
            "/api/runs/{}",
            turn.run.as_deref().unwrap_or_default()
        ))
        .await;
    let completed = run["snapshot"]["state"] == "completed";
    let passed = turn.end == "reply"
        && read_end.is_some()
        && !tools.contains(&"message")
        && completed
        && delivered
        && detail["activeRun"].is_null();
    let detail = format!("tools {tools:?}; read completed={}; visible bubbles={}; completed={completed}; result delivered once={delivered}", read_end.is_some(), visible.len());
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

/// Small talk may use presentation, but must not start work or ask for input.
pub async fn greets_without_tools(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("Hi! Just saying hello, nothing to do today.")
        .await;
    let tools: Vec<String> = turn.tools().into_iter().map(str::to_owned).collect();
    let passed = turn.end == "reply"
        && !turn.reply().trim().is_empty()
        && tools.iter().all(|tool| tool == "send_user");
    turn.outcome(passed, format!("tools {tools:?}"))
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
