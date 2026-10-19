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
