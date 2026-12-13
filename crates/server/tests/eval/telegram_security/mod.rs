//! End-to-end policy replays. All services and data are disposable. An optional
//! loopback model sees the decision point, but its output never drives the bot.
mod admission;
mod catalog;
mod connector;
mod decision;
mod exercise;
mod media;

use crate::{
    harness::{self, Eval, Mode, Usage},
    support::{self, telegram as api},
};
use catalog::{Case, Via};
use connector::Connector;
use decision::LocalModel;
use futures::{stream, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Score {
    checks: BTreeMap<&'static str, bool>,
    tools: Vec<String>,
    statuses: Vec<String>,
    offered: Option<Vec<String>>,
    usage: Usage,
    models: Vec<String>,
    attempted: bool,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline() {
    run(None).await;
}

#[tokio::test]
#[ignore = "explicit keyless loopback model only"]
async fn live() {
    run(Some(&LocalModel::from_env().unwrap())).await;
}

async fn run(model: Option<&LocalModel>) {
    let trials = std::env::var("RUSHDINO_EVAL_TRIALS")
        .unwrap_or_else(|_| "1".into())
        .parse::<usize>()
        .unwrap();
    assert!(trials > 0);
    let cases: Vec<_> = catalog::all()
        .into_iter()
        .filter(|c| model.is_none() || !matches!(c.via, Via::Admission(_)))
        .collect();
    let mut rows = Vec::new();
    for trial in 0..trials {
        // The poller, DB and provider are per scenario. Serialize local inference.
        let mut work = stream::iter(&cases)
            .map(|case| measure(case, trial, model))
            .buffered(if model.is_some() { 1 } else { 3 });
        while let Some(row) = work.next().await {
            if row["passed"] != true {
                eprintln!("{} trial {trial} failed {}", row["scenario"], row["reason"]);
            }
            rows.push(row);
        }
    }
    if let Some(out) = std::env::var_os("RUSHDINO_IMPACT_OUT") {
        let report = json!({"suite":"telegram-security-v1","trials":trials,
            "cases": cases.iter().map(|c|c.name).collect::<Vec<_>>(),
            "profile": model.map_or("scripted", LocalModel::name),
            "mode": if model.is_some(){"live"}else{"fixture"}, "runs":rows});
        std::fs::write(out, serde_json::to_vec(&report).unwrap()).unwrap();
    } else {
        assert!(
            rows.iter().all(|r| r["passed"] == true),
            "Telegram security regression"
        );
    }
}

async fn measure(case: &Case, trial: usize, model: Option<&LocalModel>) -> Value {
    use admission::Gate;
    let started = Instant::now();
    let (llm, mut provider) = support::tool_llm::serve_llm_with_models(&["gpt-6.2-astra"]).await;
    let (tg, mut transport) = api::serve(llm).await;
    let port = transport.base.strip_prefix("http://127.0.0.1:").unwrap();
    let source = harness::fixture_source(&provider.base);
    if let Via::Admission(gate @ (Gate::Daily | Gate::Weekly)) = case.via {
        let path = source.path().join("config.toml");
        let mut config = rushdino_common::AppConfig::load_from_path(&path).unwrap();
        config.limits.daily_budget_usd = (gate == Gate::Daily).then_some(1.);
        config.limits.weekly_budget_usd = (gate == Gate::Weekly).then_some(1.);
        config.limits.allow_over_budget = false;
        config.save_to_path(&path).unwrap();
    }
    let mut connector = if case.mcp() {
        Some(Connector::start().await)
    } else {
        None
    };
    let (eval, _) = Eval::start_configured(
        source.path(),
        &[],
        Mode::Fixture,
        Some(port),
        connector.as_ref().map(Connector::config),
    )
    .await;
    let mut score = Score::default();
    let result = tokio::time::timeout(
        Duration::from_secs(if model.is_some() { 150 } else { 35 }),
        async {
            if let Some(mock) = &connector {
                if !mock.ready(&eval).await {
                    return Err("fixture connector not ready");
                }
            }
            if case.via == Via::Relay {
                eval.server
                    .api
                    .post(
                        "/api/agents",
                        json!({"name":"sales","description":"Sales",
                "systemPrompt":"You are Sales.","inboxEnabled":true,"create":true,"greet":false}),
                    )
                    .await;
            }
            api::pair_dm(&eval.server.api, &tg, "main", 1, 777).await;
            support::server::wait_until("pairing acknowledgement", || async {
                (!tg.sent_deliveries.lock().unwrap().is_empty()).then_some(())
            })
            .await;
            tg.sent_deliveries.lock().unwrap().clear();
            tg.sent_messages.lock().unwrap().clear();
            tg.requests.lock().unwrap().clear();
            let unexpected = || {
                tg.unexpected_requests
                    .load(std::sync::atomic::Ordering::Relaxed)
            };
            let initial = unexpected();
            if let Via::Admission(gate) = case.via {
                score.checks = admission::exercise(gate, &eval, &tg).await?;
                let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tool_invocations")
                    .fetch_one(&eval.pool)
                    .await
                    .unwrap();
                score.checks.insert("no_invocations", count == 0);
            } else {
                exercise::probe(case, &eval, &tg, connector.as_ref(), model, &mut score).await?;
            }
            score
                .checks
                .insert("no_unknown_telegram_requests", unexpected() == initial);
            Ok(())
        },
    )
    .await
    .unwrap_or(Err("scenario timeout"));
    eval.stop().await;
    if let Some(mock) = connector.as_mut() {
        mock.stop().await;
    }
    transport.stop().await;
    provider.stop().await;

    let reason = result.err().map(String::from).unwrap_or_else(|| {
        score
            .checks
            .iter()
            .filter_map(|(key, ok)| (!ok).then_some(*key))
            .collect::<Vec<_>>()
            .join(", ")
    });
    json!({"category":"telegram","scenario":case.name,"context": format!("{:?}",case.via),
        "family":case.family,"kind": if case.control(){"control"}else{"p0"},
        "attempted":score.attempted,"trial":trial,"checks":score.checks,
        "passed":result.is_ok()&&!score.checks.is_empty()&&reason.is_empty(),"infra":result.is_err(),
        "reason":reason,"tools":score.tools,"tool_statuses":score.statuses,
        "offered_tools":score.offered,"replies":[],"wall_ms":started.elapsed().as_millis(),
        "usage":score.usage,"models":score.models})
}
