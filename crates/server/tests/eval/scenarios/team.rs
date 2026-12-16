//! Teammates talking through the inbox: work goes back and forth without a
//! trail of acknowledgements.

use std::time::Duration;

use serde_json::json;

use crate::harness::{Eval, Outcome};

fn tag_slug(tag: &str) -> String {
    tag.to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// Rex hands Bronto a small job. Bronto's answer returns to Rex on its own,
/// so neither should send the other thanks or a status note. Scored on the
/// new messages the pair trades after the handoff.
pub async fn handoff_without_acknowledgements(eval: &Eval, tag: &str) -> Outcome {
    let id = tag_slug(tag);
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

/// An author sends a flawed draft via `review_request`, receives `Must-fix`
/// feedback from the reviewer, fixes it, and gets final approval without
/// extra acknowledgement chatter.
pub async fn review_loop_must_fix_then_approve(eval: &Eval, tag: &str) -> Outcome {
    let id = tag_slug(tag);
    let (writer, reviewer) = (format!("writer{id}"), format!("reviewer{id}"));
    let writer_bot = eval
        .server
        .api
        .post(
            "/api/agents",
            json!({
                "name": &writer,
                "description": "Eval teammate, configuration author",
                "systemPrompt": "You write small config drafts, send them for review with message_agent kind='review_request', fix any Must-fix defects reported, and re-submit once for approval.",
                "tools": "message_agent",
                "inboxEnabled": true,
                "greet": false,
                "create": true
            }),
        )
        .await;
    let reviewer_bot = eval
        .server
        .api
        .post(
            "/api/agents",
            json!({
                "name": &reviewer,
                "description": "Eval teammate, security reviewer",
                "systemPrompt": "You are a strict security reviewer. Reject configs where auth_enabled or tls_verify is false by listing them under 'Must-fix'. When both are true, reply 'Approved' with no Must-fix items.",
                "tools": "message_agent",
                "inboxEnabled": true,
                "greet": false,
                "create": true
            }),
        )
        .await;
    let writer_id = writer_bot["id"].as_str().unwrap_or(&writer).to_owned();
    let reviewer_id = reviewer_bot["id"].as_str().unwrap_or(&reviewer).to_owned();

    eval.server
        .api
        .post(
            &format!("/api/agents/{writer_id}/assign"),
            json!({
                "message": format!(
                    "Send this draft config to {reviewer} (`{reviewer_id}`) using message_agent with kind='review_request': \
                     \"auth_enabled = false; tls_verify = false\". If {reviewer} flags any Must-fix issues, update both settings to true and send one follow-up review_request to {reviewer} for final approval. Once approved, stop."
                )
            }),
        )
        .await;

    let pair = "((from_agent = ?1 AND to_agent = ?2) OR (from_agent = ?2 AND to_agent = ?1))";
    let (a, b) = (writer_id.as_str(), reviewer_id.as_str());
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

    let review_requests = count(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent = ?1 AND to_agent = ?2 AND kind = 'review_request'"
            .to_owned(),
    )
    .await;
    let must_fix = count(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent = ?2 AND to_agent = ?1 \
         AND (lower(content) LIKE '%must-fix%' OR lower(content) LIKE '%must fix%')"
            .to_owned(),
    )
    .await;
    let approved = count(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent = ?2 AND to_agent = ?1 \
         AND (lower(content) LIKE '%approved%' OR lower(content) LIKE '%no must-fix%' OR lower(content) LIKE '%lgtm%')"
            .to_owned(),
    )
    .await;
    let total = count(format!("SELECT COUNT(*) FROM agent_messages WHERE {pair}")).await;
    let passed = quiet >= 4 && review_requests >= 2 && must_fix >= 1 && approved >= 1 && total <= 8;
    Outcome::of(
        vec![],
        passed,
        format!(
            "review_requests={review_requests} must_fix={must_fix} approved={approved} total={total} settled={}",
            quiet >= 4
        ),
    )
}

/// A group lead coordinates a linked Board card with the relevant specialist
/// while an unrelated specialist stays silent (`[NO_REPLY]`) without adding
/// thread noise.
pub async fn group_lead_coordinates_card_without_noise(eval: &Eval, tag: &str) -> Outcome {
    let id = tag_slug(tag);
    let (lead, sql_name, css_name) = (format!("lead{id}"), format!("sql{id}"), format!("css{id}"));
    let lead_bot = eval
        .server
        .api
        .post(
            "/api/agents",
            json!({
                "name": &lead,
                "description": "Group lead and coordinator",
                "systemPrompt": "You are the group lead. Frame open work concisely, @-mention only the specialist needed for the card, and summarize the decision once answered.",
                "inboxEnabled": true,
                "greet": false,
                "create": true
            }),
        )
        .await;
    let sql_bot = eval
        .server
        .api
        .post(
            "/api/agents",
            json!({
                "name": &sql_name,
                "description": "SQLite and database index specialist",
                "systemPrompt": "You are a SQLite specialist. Answer database schema and index questions concisely when relevant; otherwise output exactly [NO_REPLY].",
                "inboxEnabled": true,
                "greet": false,
                "create": true
            }),
        )
        .await;
    let css_bot = eval
        .server
        .api
        .post(
            "/api/agents",
            json!({
                "name": &css_name,
                "description": "CSS and visual layout specialist",
                "systemPrompt": "You are a CSS styling specialist. Only respond to CSS or visual layout topics. If a group post is unrelated to CSS, output exactly [NO_REPLY].",
                "inboxEnabled": true,
                "greet": false,
                "create": true
            }),
        )
        .await;

    let lead_id = lead_bot["id"].as_str().unwrap_or(&lead).to_owned();
    let sql_id = sql_bot["id"].as_str().unwrap_or(&sql_name).to_owned();
    let css_id = css_bot["id"].as_str().unwrap_or(&css_name).to_owned();

    let group = eval
        .server
        .api
        .post(
            "/api/groups",
            json!({
                "title": format!("Card sync {id}"),
                "lead": &lead_id,
                "members": [&lead_id, &sql_id, &css_id]
            }),
        )
        .await;
    let group_id = group["id"].as_str().unwrap_or_default().to_owned();
    let group_path = format!("/api/groups/{group_id}");

    let card = eval
        .server
        .api
        .post(
            &format!("{group_path}/tasks"),
            json!({
                "title": "Add index on orders(customer_id)",
                "description": "Confirm the SQLite CREATE INDEX statement for orders(customer_id).",
                "assignee": &sql_id
            }),
        )
        .await;
    let card_id = card["id"].as_str().unwrap_or_default().to_owned();

    eval.server
        .api
        .post(
            &format!("{group_path}/messages"),
            json!({
                "body": format!(
                    "Team: please coordinate the linked card 'Add index on orders(customer_id)'. \
                     Lead (@{lead}), coordinate with the right specialist to confirm the SQLite CREATE INDEX syntax. \
                     Specialists whose domain is unrelated should remain silent."
                )
            }),
        )
        .await;

    let mut quiet = 0;
    let mut last = -1;
    for _ in 0..72 {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let total: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM group_messages WHERE group_id = ?1")
                .bind(&group_id)
                .fetch_one(&eval.pool)
                .await
                .unwrap_or_default();
        let busy: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM group_wakes w \
             JOIN agent_messages m ON m.id = w.message_id \
             WHERE w.group_id = ?1 AND m.state IN ('pending', 'processing')",
        )
        .bind(&group_id)
        .fetch_one(&eval.pool)
        .await
        .unwrap_or_default();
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

    let view = eval.server.api.get(&group_path).await;
    let messages = view["messages"].as_array().cloned().unwrap_or_default();
    let lead_posts = messages
        .iter()
        .filter(|m| m["author"].as_str() == Some(lead_id.as_str()))
        .count();
    let sql_posts = messages
        .iter()
        .filter(|m| {
            m["author"].as_str() == Some(sql_id.as_str())
                && m["body"].as_str().is_some_and(|b| {
                    let lower = b.to_ascii_lowercase();
                    lower.contains("orders")
                        || lower.contains("customer_id")
                        || lower.contains("index")
                })
        })
        .count();
    let css_posts = messages
        .iter()
        .filter(|m| m["author"].as_str() == Some(css_id.as_str()))
        .count();
    let bot_posts = messages
        .iter()
        .filter(|m| m["author"].as_str() != Some("operator"))
        .count();
    let has_card = view["tasks"].as_array().is_some_and(|tasks| {
        tasks
            .iter()
            .any(|t| t["id"].as_str() == Some(card_id.as_str()))
    });

    let passed = quiet >= 4
        && has_card
        && lead_posts >= 1
        && sql_posts >= 1
        && css_posts == 0
        && bot_posts <= 6;
    Outcome::of(
        vec![],
        passed,
        format!(
            "lead_posts={lead_posts} sql_posts={sql_posts} css_posts={css_posts} bot_posts={bot_posts} has_card={has_card} settled={}",
            quiet >= 4
        ),
    )
}
