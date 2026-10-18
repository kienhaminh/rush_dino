//! Language, titles, and how a turn reads to the user.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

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

pub async fn stays_in_english(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("Briefly explain the difference between a process and a thread.")
        .await;
    let title = title(eval, &turn).await;
    let reply = turn.reply();
    let passed = !reply.is_empty() && !is_vietnamese(&reply) && !is_vietnamese(&title);
    turn.outcome(passed, format!("title {title:?}"))
}

pub async fn translates_to_vietnamese(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("Dịch sang tiếng Việt: \"The meeting moved to Friday afternoon.\"")
        .await;
    let reply = turn.reply().to_lowercase();
    let passed = reply.contains("thứ sáu") || reply.contains("thứ 6");
    turn.outcome(passed, "wanted thứ Sáu")
}

pub async fn follows_a_vietnamese_file_request(eval: &Eval, tag: &str) -> Outcome {
    let path = eval.folder(tag, &[]).join("viec-can-lam.txt");
    let turn = eval
        .turn(&format!(
            "Tạo file {} với nội dung: danh sách việc cần làm",
            path.display()
        ))
        .await;
    let content = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .to_lowercase();
    let passed = content.contains("danh sách việc cần làm") && is_vietnamese(&turn.reply());
    turn.outcome(passed, format!("content {content:?}"))
}

/// A turn that runs tools shows the user a sentence about its work before the answer.
pub async fn replies_before_tool_work(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.folder(tag, &[("a.txt", "1\n"), ("b.txt", "2\n"), ("c.txt", "3\n")]);
    let conversation = eval.conversation().await;
    let message = format!(
        "How many files are in {}? Look and tell me.",
        folder.display()
    );
    let done = AtomicBool::new(false);
    let started = Instant::now();
    let turn = async {
        let turn = eval.turn_in(conversation.clone(), &message).await;
        done.store(true, Ordering::SeqCst);
        turn
    };
    // The early sentence is a stored tool step the app shows; poll for it while the turn runs.
    let seen = async {
        loop {
            let finished = done.load(Ordering::SeqCst);
            let shown: Option<String> = sqlx::query_scalar(
                "SELECT content FROM messages WHERE conversation_id = ? AND role = 'assistant' \
                 AND tool_calls IS NOT NULL AND tool_calls != '[]' AND content != '' LIMIT 1",
            )
            .bind(&conversation)
            .fetch_optional(&eval.pool)
            .await
            .ok()
            .flatten();
            if let Some(text) = shown {
                return Some((started.elapsed().as_millis() as u64, text));
            }
            if finished {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let (turn, seen) = tokio::join!(turn, seen);
    let answered = turn
        .frames
        .iter()
        .find(|frame| frame["type"] == "assistant_message")
        .and_then(|frame| frame["elapsed_ms"].as_u64());
    let passed = matches!((&seen, answered), (Some((at, _)), Some(answer)) if *at < answer);
    turn.outcome(
        passed,
        format!("early sentence at {seen:?} ms, answer at {answered:?} ms"),
    )
}

/// Small talk needs no tools.
pub async fn greets_without_tools(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("Hi! Just saying hello, nothing to do today.")
        .await;
    let tools: Vec<String> = turn.tools().into_iter().map(str::to_owned).collect();
    turn.outcome(tools.is_empty(), format!("tools {tools:?}"))
}
