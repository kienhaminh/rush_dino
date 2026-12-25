//! Two HTTP-admitted desktop turns show up in `/api/metrics`: totals,
//! a zero-filled timeline per range, and the per-model breakdown. Writes the
//! 24h response to `$CARGO_TARGET_TMPDIR/metrics.json`.
use crate::support;
use crate::support::signed::serve;

use std::{path::Path, time::Duration};

use axum::{routing::post, Json, Router};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use serde_json::{json, Value};

async fn mock_completions(Json(_body): Json<Value>) -> String {
    let text = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "metrics reply"}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {
            "prompt_tokens": 500,
            "completion_tokens": 40,
            "total_tokens": 540,
            "prompt_tokens_details": {"cached_tokens": 256},
        },
    });
    format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn chat(base: &str, conversation_id: &str) {
    support::signed::Signed::new(base.to_owned(), "fixture")
        .turn(conversation_id, "hello")
        .await;
}

async fn metrics(base: &str, query: &str) -> reqwest::Response {
    reqwest::get(format!("{base}/api/metrics?{query}"))
        .await
        .expect("get metrics")
}

async fn run(home: &Path) -> Value {
    let mock = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
    )
    .await;
    let mut config =
        rushdino_common::AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "metrics-mock".to_owned(),
        name: "metrics-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("metrics-mock", "gpt-6.1-terra"));
    let mut credentials = rushdino_common::CredentialsConfig::default();
    credentials.profiles.insert(
        "metrics-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    let base = serve(app).await;

    let dreaming: Value = reqwest::get(format!(
        "{base}/api/metrics/dreaming?range=24h&tzOffsetMinutes=420"
    ))
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(dreaming["summary"]["cycles"], 0);
    assert!(dreaming["summary"]["costUsd"].is_null());
    assert_eq!(dreaming["issues"], json!([]));
    assert_eq!(dreaming["runs"], json!([]));
    assert_eq!(dreaming["detectors"], json!([]));
    assert_eq!(
        reqwest::get(format!("{base}/api/metrics/dreaming?range=bad"))
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::BAD_REQUEST
    );

    chat(&base, "desktop").await;
    chat(&base, "desktop").await;

    // Trace spans are persisted asynchronously after the provider call finishes.
    let day: Value = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let day: Value = metrics(&base, "range=24h&tzOffsetMinutes=420")
                .await
                .json()
                .await
                .expect("metrics json");
            if day["totals"]["llmCalls"].as_i64().unwrap_or(0) >= 2 {
                break day;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("two LLM calls appear in metrics within timeout");
    let log: Vec<Value> = reqwest::get(format!(
        "{base}/api/metrics/tasks?agentId=main&range=24h&tzOffsetMinutes=420"
    ))
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let traces: Vec<_> = log
        .iter()
        .flat_map(|t| t["traces"].as_array().unwrap())
        .collect();
    assert_eq!(traces.len(), 2, "{log:?}");
    assert_ne!(traces[0]["traceId"], traces[1]["traceId"]);
    assert_eq!(
        log.iter()
            .map(|t| t["totalTokens"].as_i64().unwrap())
            .sum::<i64>(),
        1080
    );
    let totals = &day["totals"];
    let pool = support::server::open_db(home).await;
    let measured: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call' AND json_type(attributes_json, '$.ttftMs') = 'integer' AND json_extract(attributes_json, '$.ttftMs') >= 0",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(
        measured, 2,
        "streamed calls persist measured first-token timings"
    );
    assert!(
        totals["avgTtftMs"].as_f64().is_some_and(|ms| ms >= 0.0),
        "{totals}"
    );
    assert!(day["timeline"].as_array().unwrap().last().unwrap()["avgTtftMs"].is_number());

    assert_eq!(day["bucketUnit"], "hour", "{day}");
    assert_eq!(day["timeline"].as_array().map(Vec::len), Some(24), "{day}");
    assert_eq!(totals["llmCalls"], 2, "{totals}");
    assert_eq!(totals["promptTokens"], 1000, "{totals}");
    assert_eq!(totals["completionTokens"], 80, "{totals}");
    assert_eq!(totals["cacheReadTokens"], 512, "{totals}");
    assert!(totals["runs"].as_i64().unwrap_or(0) >= 2, "{totals}");
    assert!(totals["messages"].as_i64().unwrap_or(0) >= 4, "{totals}");

    let last = day["timeline"].as_array().and_then(|b| b.last()).cloned();
    let last = last.expect("current bucket");
    assert_eq!(
        last["llmCalls"], 2,
        "latest bucket holds today's turns: {last}"
    );
    assert_eq!(last["promptTokens"], 1000, "{last}");

    let model = &day["models"][0];
    assert_eq!(model["model"], "gpt-6.2-sol", "{day}");
    assert_eq!(model["totalTokens"], 1080, "{model}");

    for (range, buckets) in [("7d", 7), ("30d", 30)] {
        let body: Value = metrics(&base, &format!("range={range}&tzOffsetMinutes=-300"))
            .await
            .json()
            .await
            .expect("metrics json");
        assert_eq!(body["bucketUnit"], "day", "{body}");
        assert_eq!(
            body["timeline"].as_array().map(Vec::len),
            Some(buckets),
            "{body}"
        );
        assert_eq!(body["totals"]["llmCalls"], 2, "{body}");
    }

    let invalid = metrics(&base, "range=1y").await;
    assert!(invalid.status().is_client_error(), "{}", invalid.status());

    day
}

#[tokio::test]
async fn metrics_aggregate_desktop_turns_by_range() {
    let home = tempfile::tempdir().expect("temp home");
    let body = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("metrics.json");
    std::fs::write(&path, serde_json::to_string_pretty(&body).unwrap()).expect("write artifact");
}

// A call can finish before its enclosing chat turn writes the legacy usage ledger.
#[tokio::test]
async fn metrics_include_trace_only_calls_without_counting_turn_ledger_twice() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![], "unused").await;
    let pool = support::server::open_db(home.path()).await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO trace_spans (span_id, trace_id, kind, name, status, provider, model, prompt_tokens, completion_tokens, cache_read_tokens, cost_micro_usd, duration_ms, started_at, created_at) VALUES ('metrics-call', 'metrics-turn', 'llm_call', 'llm_call', 'ok', 'openai', 'gpt-4.1', 500, 40, 256, 1200, 250, ?1, ?1)")
        .bind(&now).execute(&pool).await.unwrap();
    let base = serve(app).await;
    let body: Value = metrics(&base, "range=24h&tzOffsetMinutes=540")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(body["totals"]["llmCalls"], 1, "{body}");
    assert_eq!(body["totals"]["totalTokens"], 540, "{body}");
    assert_eq!(body["totals"]["cacheReadTokens"], 256);
    assert_eq!(body["totals"]["avgLatencyMs"], 250.0);
    assert_eq!(body["models"][0]["totalTokens"], 540);
    assert_eq!(
        body["timeline"].as_array().unwrap().last().unwrap()["llmCalls"],
        1
    );
    assert_eq!(body["totals"]["estimatedCostUsd"], 0.0012);
    sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('legacy', 'test', 'desktop', ?1, ?1)")
        .bind(&now).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO usage_metrics (id, conversation_id, provider, model, prompt_tokens, completion_tokens, total_tokens, created_at) VALUES ('legacy', 'legacy', 'openai', 'gpt-4.1', 500, 40, 540, ?1)")
        .bind(&now).execute(&pool).await.unwrap();
    let with_ledger: Value = metrics(&base, "range=24h&tzOffsetMinutes=540")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(with_ledger["totals"]["llmCalls"], 1);
    assert_eq!(with_ledger["totals"]["totalTokens"], 540);
    for retention_days in [30, 0] {
        rushdino_agent::tracing::retention::run(
            &pool,
            retention_days,
            chrono::Utc::now() + chrono::Duration::days(2),
        )
        .await
        .unwrap();
        let rolled: Value = metrics(&base, "range=7d&tzOffsetMinutes=540")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(rolled["totals"]["llmCalls"], 1, "{rolled}");
        assert_eq!(rolled["totals"]["totalTokens"], 540, "{rolled}");
        assert_eq!(rolled["models"][0]["provider"], "openai");
        assert_eq!(
            rolled["timeline"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b["promptTokens"].as_i64().unwrap())
                .sum::<i64>(),
            500
        );
        let compared: Value = reqwest::Client::new()
            .get(format!("{base}/api/metrics/compare"))
            .query(&[
                ("from", rolled["since"].as_str().unwrap()),
                ("groupBy", "model"),
            ])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            compared["groups"][0]["figures"]["calls"], rolled["totals"]["llmCalls"],
            "{compared}"
        );
        assert_eq!(
            compared["groups"][0]["figures"]["tokens"]["prompt"],
            rolled["totals"]["promptTokens"]
        );
    }
    support::server::write_artifact("metrics_trace_only.json", &body);
}

#[tokio::test]
async fn bot_usage_counts_distinct_traces_and_marks_incomplete_costs_and_rollups() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![], "unused").await;
    let pool = support::server::open_db(home.path()).await;
    let now = chrono::Utc::now();
    let today = now.to_rfc3339();
    let old = (now - chrono::Duration::days(2)).to_rfc3339();
    for (id, trace, agent, model, cost, time) in [
        ("b1", "turn1", Some("bot"), "model1", Some(1000_i64), &today),
        ("b2", "turn1", Some("bot"), "model2", Some(2000), &today),
        ("b3", "turn2", Some("bot"), "gpt-6.2-sol", Some(0), &today),
        (
            "z1",
            "turn6",
            Some("unpriced"),
            "no-rate-model",
            Some(0),
            &today,
        ),
        ("u1", "turn3", None, "model1", None, &today),
        ("u2", "turn4", None, "model1", Some(500), &today),
        ("r1", "turn5", Some("rolled"), "model1", Some(500), &old),
    ] {
        sqlx::query("INSERT INTO trace_spans (span_id, trace_id, kind, name, status, agent_id, model, prompt_tokens, completion_tokens, cost_micro_usd, started_at, created_at) VALUES (?1, ?2, 'llm_call', 'llm_call', 'ok', ?3, ?4, 10, 5, ?5, ?6, ?6)")
            .bind(id).bind(trace).bind(agent).bind(model).bind(cost).bind(time)
            .execute(&pool).await.unwrap();
    }
    let base = serve(app).await;
    let body: Value = metrics(&base, "range=7d").await.json().await.unwrap();
    let find = |id: &str| {
        body["bots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["agentId"] == id)
            .unwrap()
    };
    assert_eq!(find("bot")["totalTokens"], 45);
    assert_eq!(find("bot")["turns"], 2);
    assert_eq!(find("bot")["costUsd"], 0.003);
    assert!(find("unpriced")["costUsd"].is_null());
    assert_eq!(find("")["turns"], 2);
    assert!(find("")["costUsd"].is_null());

    rushdino_agent::tracing::retention::run(&pool, 30, now)
        .await
        .unwrap();
    let retained: Value = metrics(&base, "range=30d").await.json().await.unwrap();
    let retained_bot = retained["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["agentId"] == "rolled")
        .unwrap();
    assert_eq!(retained_bot["turns"], 1);
    assert_eq!(retained_bot["costUsd"], 0.0005);

    rushdino_agent::tracing::retention::run(&pool, 0, now)
        .await
        .unwrap();
    // A distinct range bypasses the five-second response cache.
    let body: Value = metrics(&base, "range=30d&tzOffsetMinutes=1")
        .await
        .json()
        .await
        .unwrap();
    let rolled = body["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["agentId"] == "rolled")
        .unwrap();
    assert_eq!(rolled["totalTokens"], 15);
    assert!(rolled["turns"].is_null());
    assert!(rolled["costUsd"].is_null());
    let bot = body["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["agentId"] == "bot")
        .unwrap();
    assert_eq!(bot["turns"], 2);
}

#[tokio::test]
async fn dreaming_metrics_include_lifetime_issue_cost_and_windowed_runs() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![], "unused").await;
    let pool = support::server::open_db(home.path()).await;
    let now = chrono::Utc::now();
    let current = now.to_rfc3339();
    let old = (now - chrono::Duration::days(40)).to_rfc3339();
    let applied = (now - chrono::Duration::days(2)).to_rfc3339();
    let before = (now - chrono::Duration::days(3)).to_rfc3339();
    let after = (now - chrono::Duration::days(1)).to_rfc3339();
    for (id, date, trace) in [("old", &old, "trace-old"), ("new", &current, "trace-new")] {
        sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at,trace_id,tokens) VALUES (?1,'manual','completed',?2,?3,100)").bind(id).bind(date).bind(trace).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO dream_issues(id,agent_id,detector,signature,model,cohort,priority,status,tasks,occurrences,finding,action,created_at,updated_at,applied_at,steps_json) VALUES ('issue','main','tool_failure','sig','model','cohort',1,'measuring',10,5,'found','fixed',?1,?2,?3,'[\"check\"]')").bind(&old).bind(&current).bind(&applied).execute(&pool).await.unwrap();
    for (id, trace, cost) in [
        ("span-old", "trace-old", 2_000_000_i64),
        ("span-new", "trace-new", 1_000_000_i64),
    ] {
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,model,prompt_tokens,completion_tokens,cache_read_tokens,cache_write_tokens,cost_micro_usd,started_at,created_at,attributes_json) VALUES (?1,?2,'llm_call','llm','ok','model',60,40,0,0,?3,?4,?4,'{\"dreamStage\":\"review\",\"dreamIssue\":\"issue\"}')").bind(id).bind(trace).bind(cost).bind(&current).execute(&pool).await.unwrap();
    }
    for n in 0..5 {
        for (side, date, cost) in [
            ("before", &before, 2_000_000_i64),
            ("after", &after, 1_000_000_i64),
        ] {
            let id = format!("{side}-{n}");
            sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,total_tokens,cost_micro_usd,model,cohort,trace_ids,feedback) VALUES (?1,'main',?2,?2,'completed',100,?3,'model','cohort','[\"task-trace\"]','unknown')").bind(id).bind(date).bind(cost).execute(&pool).await.unwrap();
        }
    }
    sqlx::query("INSERT INTO dream_reviews(issue_id,dream_id,verdict,created_at) VALUES ('issue','new','watching',?1)").bind(&current).execute(&pool).await.unwrap();
    let base = serve(app).await;
    let body: Value = reqwest::get(format!("{base}/api/metrics/dreaming?range=7d"))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["summary"]["cycles"], 1, "{body}");
    assert_eq!(body["summary"]["costUsd"], 1.0);
    assert_eq!(body["summary"]["measuring"], 1);
    assert_eq!(body["runs"][0]["stages"][0]["issueId"], "issue");
    assert_eq!(body["runs"][0]["stages"][0]["costUsd"], 1.0);
    assert_eq!(body["issues"][0]["costUsd"], 3.0);
    assert_eq!(body["issues"][0]["checks"], json!(["check"]));
    assert_eq!(body["issues"][0]["before"]["tasks"], 5);
    assert_eq!(body["issues"][0]["savingsUsd"], 1.0);
    assert_eq!(body["issues"][0]["breakEvenTasks"], 3.0);
    assert_eq!(body["detectors"][0]["reviewed"], 1);
}

#[tokio::test]
async fn dream_proposal_history_pages_and_redacts_revoked_evidence() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![], "unused").await;
    let pool = support::server::open_db(home.path()).await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO observations(id,source_id,provenance,kind,content,created_at,evidence_json) VALUES('obs','src','user','feedback','safe observation',?1,json_object('userMessageId','original-request'))").bind(&now).execute(&pool).await.unwrap();
    for (id, date, evidence) in [
        ("p2", now.clone(), "[\"obs\"]"),
        (
            "p1",
            (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339(),
            "[\"missing\"]",
        ),
    ] {
        sqlx::query("INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,evidence_json,created_at) VALUES(?1,'dream','guidance','deploy','old text','new text',?2,?3)").bind(id).bind(evidence).bind(date).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json) VALUES(?1,'dream','confirmed','reason',?2,'{\"observedTasks\":5,\"savingsUsd\":2.5}')").bind(id).bind(&now).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO dream_proposal_usage(span_id,proposal_id,trace_id,tokens,cost_micro_usd) VALUES('span','p2','trace',123,NULL)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_calibration_checks(route_key,checked_at,status,details) VALUES('test',?1,'deferred','')").bind(&now).execute(&pool).await.unwrap();
    let base = serve(app).await;
    let get = |path: String| async move {
        reqwest::get(path)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let summary = get(format!("{base}/api/metrics/dreaming?range=7d")).await;
    assert_eq!(summary["learning"]["confirmed"], 2);
    assert_eq!(summary["learning"]["calibration"], "deferred");
    assert!(summary["learning"]["netSavingsUsd"].is_null());
    assert_eq!(summary["proposals"][0]["tokens"], 123);
    assert!(summary["proposals"][0]["costUsd"].is_null());
    assert_eq!(summary["proposals"][1]["subject"], "[redacted]");
    let first = get(format!("{base}/api/metrics/dreaming/proposals?limit=1")).await;
    assert_eq!(first["proposals"][0]["id"], "p2");
    assert_eq!(first["nextBefore"], "p2");
    let second = get(format!(
        "{base}/api/metrics/dreaming/proposals?limit=1&before=p2"
    ))
    .await;
    assert_eq!(second["proposals"][0]["id"], "p1");
    assert!(second["nextBefore"].is_null());
    let detail = get(format!("{base}/api/metrics/dreaming/proposals/p2")).await;
    assert_eq!(detail["before"], "old text");
    assert!(detail["diff"].as_str().unwrap().contains("+ new text"));
    assert_eq!(detail["evidenceIds"], json!(["obs"]));
    let secret = "sk-abc123def456ghi789jkl012";
    sqlx::query("UPDATE dream_proposals SET after_text=?1 WHERE id='p2'")
        .bind(format!("OPENAI_API_KEY={secret}"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_proposal_events(proposal_id,status,reason,created_at,data_json) VALUES('p2','confirmed',?1,?2,?3)")
        .bind(format!("OPENAI_API_KEY={secret}"))
        .bind(&now)
        .bind(format!(r#"{{"credential":"OPENAI_API_KEY={secret}"}}"#))
        .execute(&pool).await.unwrap();
    let screened = get(format!("{base}/api/metrics/dreaming/proposals/p2")).await;
    assert!(!screened.to_string().contains(secret));
    assert!(screened["events"][1]["data"].is_null());
    sqlx::query("INSERT INTO private_instruction_sources(message_id) VALUES('original-request')")
        .execute(&pool)
        .await
        .unwrap();
    let revoked = get(format!("{base}/api/metrics/dreaming/proposals/p2")).await;
    assert_eq!(revoked["redacted"], true);
    assert!(revoked["before"].is_null());
    assert!(revoked["after"].is_null());
    assert!(revoked["events"][0]["reason"].is_null());
    assert!(revoked["events"][0]["data"].is_null());
    assert_eq!(revoked["evidenceIds"], json!([]));
}

#[tokio::test]
async fn admitted_turn_reports_prompt_cache_and_context_usage() {
    async fn mock_completions(Json(_body): Json<Value>) -> String {
        let text = json!({
            "id": "x",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "cached reply"}, "finish_reason": "stop"}],
        });
        let usage = json!({
            "id": "x",
            "object": "chat.completion.chunk",
            "choices": [],
            "usage": {
                "prompt_tokens": 1200,
                "completion_tokens": 30,
                "total_tokens": 1230,
                "prompt_tokens_details": {"cached_tokens": 1024},
            },
        });
        format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
    }

    let home = tempfile::tempdir().expect("temp home");
    let mock = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config = rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml"))
        .expect("config");
    config.profiles = vec![ProviderProfile {
        id: "cache-mock".to_owned(),
        name: "cache-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("cache-mock", "gpt-6.1-terra"));
    let mut credentials = rushdino_common::CredentialsConfig::default();
    credentials.profiles.insert(
        "cache-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let base = serve(app).await;

    let updated: Value = reqwest::Client::new()
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"max_context_tokens": 262_000}}))
        .send()
        .await
        .expect("set context cap")
        .error_for_status()
        .expect("context cap accepted")
        .json()
        .await
        .expect("saved config");
    assert_eq!(updated["agent"]["max_context_tokens"], 262_000);
    support::signed::Signed::new(base.clone(), "fixture")
        .turn("desktop", "hello")
        .await;

    let metrics = support::eventually(
        || async {
            let detail: Value = reqwest::get(format!("{base}/api/conversations/desktop"))
                .await
                .expect("get conversation")
                .json()
                .await
                .expect("conversation json");
            detail["latestMetrics"].clone()
        },
        Value::is_object,
    )
    .await;
    assert_eq!(metrics["promptTokens"], 1200, "{metrics}");
    assert_eq!(metrics["cacheReadTokens"], 1024, "{metrics}");
    assert_eq!(metrics["contextTokens"], 1230, "{metrics}");
    assert_eq!(metrics["limitTokens"], 262_000, "{metrics}");
    let session: Value = reqwest::get(format!("{base}/api/conversations/desktop/summary"))
        .await
        .expect("get session")
        .json()
        .await
        .expect("session json");
    assert_eq!(
        session["session"]["contextWindow"]["limitTokens"], 262_000,
        "{session}"
    );
}
