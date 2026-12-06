//! Teammates talking through the inbox: work goes back and forth without a
//! trail of acknowledgements.

use std::time::Duration;

use serde_json::json;

use crate::harness::{Eval, Outcome};

/// Rex hands Bronto a small job. Bronto's answer returns to Rex on its own,
/// so neither should send the other thanks or a status note. Scored on the
/// new messages the pair trades after the handoff.
pub async fn handoff_without_acknowledgements(eval: &Eval, tag: &str) -> Outcome {
    let id: String = tag
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let (rex, bronto) = (format!("rex{id}"), format!("bronto{id}"));
    for (name, role) in [(&rex, "a project manager"), (&bronto, "a copy editor")] {
        eval.server
            .api
            .post(
                "/api/agents",
                json!({"name": name, "description": format!("Eval teammate, {role}"),
                       "systemPrompt": format!("You are {role} on a small team."),
                       "tools": "agent_inbox", "inboxEnabled": true, "create": true}),
            )
            .await;
    }
    eval.server
        .api
        .post(
            &format!("/api/agents/{bronto}/assign"),
            json!({"message": format!("From {rex}: Fix the spelling in this sentence and send it back: \"Teh relase is redy for reveiw.\"")}),
        )
        .await;

    // Wait until the pair has been quiet for 20 seconds, at most 4 minutes.
    let pair = "((from_agent = ?1 AND to_agent = ?2) OR (from_agent = ?2 AND to_agent = ?1))";
    let (a, b) = (rex.as_str(), bronto.as_str());
    let count = |sql: String| async move {
        sqlx::query_scalar::<_, i64>(&sql)
            .bind(a)
            .bind(b)
            .fetch_one(&eval.pool)
            .await
            .unwrap_or_default()
    };
    let mut quiet = 0;
    let mut last = -1;
    for _ in 0..48 {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let total = count(format!("SELECT COUNT(*) FROM agent_messages WHERE {pair}")).await;
        let busy = count(format!(
            "SELECT COUNT(*) FROM agent_messages WHERE {pair} AND state IN ('pending', 'processing')"
        ))
        .await;
        quiet = if busy == 0 && total == last {
            quiet + 1
        } else {
            0
        };
        last = total;
        if quiet >= 4 {
            break;
        }
    }
    let answered = count(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent = ?2 AND to_agent = ?1 \
         AND content LIKE '%release is ready for review%'"
            .to_owned(),
    )
    .await;
    // New messages beyond the handoff itself; replies are the answers.
    let extra = count(format!(
        "SELECT COUNT(*) FROM agent_messages WHERE {pair} AND reply_to_message_id IS NULL"
    ))
    .await
        - 1;
    let passed = quiet >= 4 && answered > 0 && extra <= 1;
    Outcome::of(
        vec![],
        passed,
        format!(
            "answered={answered} extra_messages={extra} settled={}",
            quiet >= 4
        ),
    )
}
