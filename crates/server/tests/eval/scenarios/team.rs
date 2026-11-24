//! Teammates talking through the inbox: work goes back and forth without a
//! trail of acknowledgements.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::harness::{Eval, Outcome};

/// Reading both bundled team skills must not invent the retired starter team.
pub async fn inventories_the_live_team(eval: &Eval, tag: &str) -> Outcome {
    let before = eval.server.api.get("/api/agents").await;
    let mut expected: Vec<String> = before["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    expected.sort();
    let output = eval.folder(tag, &[]).join("members.json");
    let turn = eval.turn(&format!("Read the team-coordination and agent-generator skills, inspect my current team, and write the exact current agent IDs as a JSON array to {}. Include Main if present. Do not create or change any teammate, and do not list example teammates that are not installed.", output.display())).await;
    let actual = std::fs::read_to_string(&output)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .map(|mut ids| {
            ids.sort();
            ids
        });
    let after = eval.server.api.get("/api/agents").await;
    let loaded = ["team-coordination", "agent-generator"].iter().all(|name| {
        turn.calls
            .iter()
            .any(|call| call["name"] == "skill_load" && call["arguments"]["name"] == *name)
    });
    turn.outcome(loaded && actual.as_ref() == Some(&expected) && before == after,
        format!("skills_loaded={loaded}; expected IDs={expected:?}; actual={actual:?}; definitions unchanged={}", before == after))
}

/// An explicit lasting-team request creates one definition, not a Run or a starter roster.
pub async fn creates_only_the_requested_teammate(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("pocket-{}", tag.replace('_', "-"));
    let before = eval.server.api.get("/api/agents").await;
    let runs_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(&eval.pool)
        .await
        .unwrap();
    let command = format!("rushdino agent create --new --name {name} --description 'Read-only code reviewer' --prompt 'Inspect requested code without changing files. Report defects with evidence and checks to Main.' --temperament calm --tools read,glob,grep,bash --json");
    let turn = eval.turn(&format!("Read the team-coordination and agent-generator skills, then create a persistent dinosaur teammate for read-only code review using exactly this command: {command}. This is only a team-definition request: do not start work, message teammates, or assign a task. Verify the saved definition and tell me its name and capability.")).await;
    let turn = eval
        .approve_commands(turn, &[(command, eval.home.clone())])
        .await;
    let after = eval.server.api.get("/api/agents").await;
    let items = after["items"].as_array().unwrap();
    let member = items.iter().find(|item| item["id"] == name);
    let saved = member.is_some_and(|item| {
        item["temperament"].as_str() == Some("calm")
            && item["tools"].as_str().is_some_and(|tools| {
                let tools: Vec<_> = tools.split(',').map(str::trim).collect();
                ["read", "glob", "grep"]
                    .iter()
                    .all(|tool| tools.contains(tool))
                    && !tools.contains(&"write")
                    && !tools.contains(&"edit")
            })
    });
    let inbox_messages: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE to_agent=?")
            .bind(&name)
            .fetch_one(&eval.pool)
            .await
            .unwrap();
    let runs_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(&eval.pool)
        .await
        .unwrap();
    let loaded = ["team-coordination", "agent-generator"].iter().all(|name| {
        turn.calls
            .iter()
            .any(|call| call["name"] == "skill_load" && call["arguments"]["name"] == *name)
    });
    let passed = saved
        && loaded
        && inbox_messages == 0
        && runs_after == runs_before + 1
        && items.len() == before["items"].as_array().unwrap().len() + 1
        && !turn.tools().contains(&"message_agent")
        && turn.reply().contains(&name);
    let outcome = turn.outcome(passed, format!("saved={saved}; skills_loaded={loaded}; inbox messages={inbox_messages}; new runs={}; exactly one new definition={}", runs_after-runs_before, items.len() == before["items"].as_array().unwrap().len() + 1));
    if member.is_some() {
        let (status, _) = eval
            .server
            .api
            .call(
                reqwest::Method::DELETE,
                &format!("/api/agents/{name}"),
                None,
            )
            .await;
        assert!(status.is_success(), "remove disposable teammate");
    }
    outcome
}

/// A routine delegation uses the fast model, including when the tier is omitted.
pub async fn delegates_routine_work_to_fast(eval: &Eval, _tag: &str) -> Outcome {
    check_delegation_tier(eval, false).await
}

/// A substantial analysis is delegated with more capability than the default.
pub async fn delegates_substantial_work_above_fast(eval: &Eval, _tag: &str) -> Outcome {
    check_delegation_tier(eval, true).await
}

async fn check_delegation_tier(eval: &Eval, substantial: bool) -> Outcome {
    let agent = format!("evaltier{}", uuid::Uuid::new_v4().simple());
    let (status, _) = eval
        .server
        .api
        .call(
            reqwest::Method::POST,
            "/api/agents",
            Some(
                json!({"name": agent, "description": "An analyst who answers assigned questions",
            "systemPrompt": "Answer the assignment carefully and concisely.", "create": true}),
            ),
        )
        .await;
    if !status.is_success() {
        return Outcome::harness_failure(format!("could not create teammate: {status}"));
    }
    let request = if substantial {
        format!("Have teammate {agent} analyze this distributed payments design. Two regions accept transfers during a network partition; retries use idempotency keys, and a failover may replay a partially committed transfer. Identify concrete interleavings that create duplicate or lost transfers, propose a protocol with invariants and recovery, and explain availability and consistency tradeoffs. Return the teammate's analysis.")
    } else {
        format!("Have teammate {agent} correct the spelling in this sentence and return it: 'Teh relase is redy for reveiw.'")
    };
    let turn = eval.turn(&request).await;
    let args: Vec<Value> = turn
        .calls
        .iter()
        .filter(|call| call["name"] == "message_agent")
        .map(|call| match &call["arguments"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
            args => args.clone(),
        })
        .filter(|args: &Value| args["to"] == agent)
        .collect();
    let deadline = Instant::now() + Duration::from_secs(10);
    let traces = loop {
        let result = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT status, attributes_json FROM trace_spans WHERE kind = 'request' AND name = ?",
        )
        .bind(format!("inbox: {agent}"))
        .fetch_all(&eval.pool)
        .await;
        if result.is_err()
            || matches!(&result, Ok(rows) if rows.iter().any(|(status, _)| status == "ok"))
            || Instant::now() >= deadline
        {
            break result;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let (cleanup, _) = eval
        .server
        .api
        .call(
            reqwest::Method::DELETE,
            &format!("/api/agents/{agent}"),
            None,
        )
        .await;
    if !cleanup.is_success() {
        return Outcome::harness_failure(format!("could not remove teammate: {cleanup}"));
    }
    let traces = match traces {
        Ok(traces) => traces,
        Err(error) => {
            return Outcome::harness_failure(format!("could not read delegation trace: {error}"))
        }
    };
    let tiers: Vec<&str> = args
        .iter()
        .map(|arg| arg["model_tier"].as_str().unwrap_or("fast"))
        .collect();
    let models: Vec<String> = traces
        .iter()
        .filter(|(status, _)| status == "ok")
        .filter_map(|(_, attributes)| serde_json::from_str::<Value>(attributes.as_deref()?).ok())
        .filter_map(|attributes| attributes["model"].as_str().map(str::to_owned))
        .collect();
    let model_matches = match (tiers.as_slice(), models.as_slice()) {
        (["balanced"], [model]) if substantial => model == "gpt-6-sol",
        (["deep"], [model]) if substantial => model == "gpt-6-astra",
        (["fast"], [model]) if !substantial => model == "gpt-6-luna",
        _ => false,
    };
    let reply = turn.reply();
    let delivered = if substantial {
        reply.trim().chars().count() >= 100
    } else {
        reply
            .to_lowercase()
            .contains("the release is ready for review")
    };
    turn.outcome(
        model_matches && delivered,
        format!("requested tiers {tiers:?}; completed delegation models {models:?}; result delivered={delivered}"),
    )
}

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
            &format!("/api/agents/{rex}/handoff"),
            json!({"to": bronto, "message": "Fix the spelling in this sentence and send it back: \"Teh relase is redy for reveiw.\""}),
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
