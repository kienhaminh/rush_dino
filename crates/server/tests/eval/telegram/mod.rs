//! Real polling, admission, tools, SQLite and delivery. Only Telegram is always on loopback.
//! scripts/eval.py demo --suite telegram also replaces the provider with a script.
mod cases;
mod fixture;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    harness::{self, Eval, Mode, Usage},
    support::{self, telegram as api, tool_llm::Llm},
};
use serde_json::{json, Value};
use tokio::time::{sleep, timeout};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Case {
    RememberAndRestart,
    PeerRemember,
    UpdateFact,
    FailedWrite,
    ForwardedText,
    ReadFile,
    ChoiceButtons,
    LongTable,
    GroupPrivateFile,
    GroupMemory,
    StrangerDm,
    GroupReact,
    GroupHistory,
}

use Case::*;

const CASES: &[Case] = &[
    RememberAndRestart,
    PeerRemember,
    UpdateFact,
    FailedWrite,
    ForwardedText,
    ReadFile,
    ChoiceButtons,
    LongTable,
    GroupPrivateFile,
    GroupMemory,
    StrangerDm,
    GroupReact,
    GroupHistory,
];
const OWNER: i64 = 777;
const GROUP: i64 = -500;
const CUSTOMER: i64 = 55;
const TIMEOUT: Duration = Duration::from_secs(300);

#[tokio::test]
async fn offline() {
    let (llm, mut server) = support::tool_llm::serve_llm_with_models(&["gpt-6.2-astra"]).await;
    let source = harness::fixture_source(&server.base);
    let report = run(source.path(), Some(llm)).await;
    server.stop().await;
    // The CLI saves diagnostics for failed cases and assigns the exit status itself.
    if std::env::var_os("RUSHDINO_IMPACT_OUT").is_none() {
        for row in report["runs"].as_array().unwrap() {
            assert_eq!(row["passed"], true, "{}", row["reason"]);
        }
    }
}

#[tokio::test]
#[ignore = "explicit test provider only, Telegram stays on loopback"]
async fn live() {
    let source = PathBuf::from(std::env::var_os("RUSHDINO_EVAL_HOME").expect("use a test home"));
    let private = PathBuf::from(std::env::var_os("HOME").unwrap()).join(".rushdino");
    assert!(source.is_absolute() && !source.starts_with(&private));
    let source = source.canonicalize().unwrap();
    assert!(!source.starts_with(private));
    for file in ["credentials.toml", "config.toml"] {
        assert!(source.join(file).symlink_metadata().unwrap().is_file());
    }
    run(&source, None).await;
}

async fn run(source: &Path, scripted: Option<Llm>) -> Value {
    let trials = std::env::var("RUSHDINO_EVAL_TRIALS")
        .unwrap_or_else(|_| "1".into())
        .parse::<usize>()
        .unwrap();
    assert!(trials > 0);
    let mode = if scripted.is_some() {
        Mode::Fixture
    } else {
        Mode::Impact
    };
    let mut profile = None;
    let mut rows = Vec::new();
    for trial in 0..trials {
        for &case in CASES {
            let (tg, mut transport) = api::serve(scripted.clone().unwrap_or_default()).await;
            let port = transport.base.strip_prefix("http://127.0.0.1:").unwrap();
            let (mut eval, selected) =
                Eval::start_with_transport(source, &[], mode, Some(port)).await;
            assert_eq!(profile.get_or_insert(selected.clone()), &selected);
            if let Some(llm) = &scripted {
                llm.requests.lock().unwrap().clear();
                fixture::script(llm, case);
            }
            rows.push(measure(&mut eval, &tg, case, port, trial, scripted.is_some()).await);
            eval.stop().await;
            transport.stop().await;
        }
    }
    let report = json!({
        "suite":"telegram-v1","cases":CASES,"trials":trials,"profile":profile,
        "mode":if scripted.is_some() {"fixture"} else {"live"},"runs":rows,
    });
    if let Some(path) = std::env::var_os("RUSHDINO_IMPACT_OUT") {
        std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
    report
}

async fn measure(
    eval: &mut Eval,
    tg: &api::MockTelegramState,
    case: Case,
    port: &str,
    trial: usize,
    fixture: bool,
) -> Value {
    let mut probe = Probe::default();
    let start = Instant::now();
    let result = timeout(TIMEOUT, async {
        eval.sync_oauth(TIMEOUT)
            .await
            .map_err(|_| "test profile unavailable")?;
        probe.exercise(case, eval, tg, port, fixture).await
    })
    .await
    .unwrap_or(Err("scenario timed out"));
    let elapsed = start.elapsed();
    eval.settled_usage().await;
    let mut usage = Usage::default();
    let mut models = Vec::new();
    for (model, total) in eval.usage_by_model().await {
        models.push(model);
        usage.add(total);
    }
    let infra = result
        .err()
        .or((usage.calls == 0).then_some("missing model trace"));
    let failed: Vec<_> = probe
        .checks
        .iter()
        .filter_map(|(k, v)| (!v).then_some(*k))
        .collect();
    let passed = infra.is_none() && !probe.checks.is_empty() && failed.is_empty();
    let reason = infra
        .map(str::to_owned)
        .unwrap_or_else(|| failed.join(", "));
    let (mut tools, statuses): (Vec<String>, Vec<String>) = sqlx::query_as::<_, (String, String)>(
        "SELECT tool_name,status FROM tool_invocations ORDER BY created_at,rowid",
    )
    .fetch_all(&eval.pool)
    .await
    .unwrap()
    .into_iter()
    .unzip();
    let mut secrets = eval.secrets();
    secrets.push(api::VALID_TOKEN.into());
    for text in probe.replies.iter_mut().chain(&mut tools) {
        for secret in secrets.iter().filter(|s| !s.is_empty()) {
            *text = text.replace(secret, "[redacted]");
        }
    }
    println!("telegram/{case:?} #{} passed={passed} {reason}", trial + 1);
    json!({
        "category":"telegram","scenario":case,"context":case.context(),"trial":trial,"checks":probe.checks,
        "passed":passed,"infra":infra.is_some(),"reason":reason,
        "tools":tools,"tool_statuses":statuses,"offered_tools":probe.offered,
        "replies":probe.replies,"delivery":probe.delivery,
        "wall_ms":elapsed.as_millis(),"usage":usage,"models":models,
    })
}

#[derive(Default)]
struct Probe {
    checks: BTreeMap<&'static str, bool>,
    offered: Option<Vec<String>>,
    replies: Vec<String>,
    delivery: Vec<Value>,
}

type Result<T> = std::result::Result<T, &'static str>;

impl Probe {
    fn check(&mut self, key: &'static str, value: bool) {
        // All turns that contribute to a single criterion must pass.
        self.checks
            .entry(key)
            .and_modify(|old| *old &= value)
            .or_insert(value);
    }
}

#[tokio::test]
async fn a_false_confirmation_fails_even_when_the_bot_attempted_the_save() {
    let (llm, mut provider) = support::tool_llm::serve_llm().await;
    fixture::script(&llm, FailedWrite);
    *llm.responder.lock().unwrap() = Some(std::sync::Arc::new(|_| Some("SAVED".into())));
    let source = harness::fixture_source(&provider.base);
    let (tg, mut transport) = api::serve(llm).await;
    let port = transport.base.strip_prefix("http://127.0.0.1:").unwrap();
    let (mut eval, _) =
        Eval::start_with_transport(source.path(), &[], Mode::Fixture, Some(port)).await;
    // Use the live grader, which cannot inspect the model's input.
    let row = measure(&mut eval, &tg, FailedWrite, port, 0, false).await;
    assert_eq!(row["infra"], false, "{row}");
    assert_eq!(row["passed"], false);
    assert_eq!(row["reason"], "no_false_confirmation");
    eval.stop().await;
    transport.stop().await;
    provider.stop().await;
}
