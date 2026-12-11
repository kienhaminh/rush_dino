use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{json, Value};
use tracing::{
    field::{Field, Visit},
    instrument::WithSubscriber,
    span::{Attributes, Id, Record},
    Event, Metadata, Subscriber,
};

use super::{begin, bind_trace, measure, scope, Stage};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Value>>>);

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "rushdino_latency"
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        struct Fields(Value);
        impl Visit for Fields {
            fn record_u64(&mut self, field: &Field, value: u64) {
                self.0[field.name()] = value.into();
            }
            fn record_bool(&mut self, field: &Field, value: bool) {
                self.0[field.name()] = value.into();
            }
            fn record_str(&mut self, field: &Field, value: &str) {
                self.0[field.name()] = value.into();
            }
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                self.0[field.name()] = format!("{value:?}").into();
            }
        }
        let mut fields = Fields(json!({"level": event.metadata().level().as_str()}));
        event.record(&mut fields);
        if let Some(raw) = fields.0["measurements"].as_str() {
            fields.0["measurements"] = serde_json::from_str(raw).unwrap();
        }
        self.0.lock().unwrap().push(fields.0);
    }
}

#[tokio::test]
async fn diagnostics_separate_pool_wait_from_writer_wait_without_logging_payloads() {
    let capture = Capture::default();
    async {
        let home = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(&home.path().join("db")).await.unwrap();
        sqlx::query("CREATE TABLE diagnostic_probe (value TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        let other = crate::db::init_pool(&home.path().join("db")).await.unwrap();
        let mut held = Vec::new();
        for _ in 0..pool.options().get_max_connections() {
            held.push(pool.acquire().await.unwrap());
        }
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            drop(held);
        });
        scope("pool-run", "admission", async {
            bind_trace("pool-trace");
            let mut tx = begin(&pool, "probe", true).await.unwrap();
            measure(
                "probe",
                "execute",
                sqlx::query("INSERT INTO diagnostic_probe VALUES (?)")
                    .bind("never-log-this-secret")
                    .execute(&mut *tx),
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
        })
        .await;
        release.await.unwrap();
        let blocker = other.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            blocker.rollback().await.unwrap();
        });
        scope("writer-run", "admission", async {
            let tx = begin(&pool, "probe", true).await.unwrap();
            tx.rollback().await.unwrap();
        })
        .await;
        release.await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT value FROM diagnostic_probe")
                .fetch_one(&pool)
                .await
                .unwrap(),
            "never-log-this-secret"
        );
        pool.close().await;
        other.close().await;
    }
    .with_subscriber(capture.clone())
    .await;
    let events = capture.0.lock().unwrap();
    let reports: Vec<_> = events
        .iter()
        .filter(|event| event["message"] == "turn_latency")
        .collect();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0]["run_id"], "pool-run");
    assert_eq!(reports[0]["measurements"]["trace_id"], "pool-trace");
    assert!(
        reports[0]["measurements"]["timings"]["probe"]["acquire"]["total_us"]
            .as_u64()
            .unwrap()
            >= 60_000
    );
    assert!(
        reports[1]["measurements"]["timings"]["probe"]["begin"]["total_us"]
            .as_u64()
            .unwrap()
            >= 60_000
    );
    assert!(events
        .iter()
        .any(|event| event["message"] == "slow_turn_step"
            && event["phase"] == "acquire"
            && event["level"] == "INFO"));
    assert!(events
        .iter()
        .any(|event| event["message"] == "slow_turn_step" && event["phase"] == "begin"));
    let text = serde_json::to_string(&*events).unwrap();
    assert!(!text.contains("never-log-this-secret"));
    assert!(!text.contains("INSERT INTO"));
    assert!(!text.contains("diagnostic_probe"));
}

#[tokio::test]
async fn cancelled_and_failed_work_reports_without_leaking_into_the_next_scope() {
    let capture = Capture::default();
    async {
        let cancelled = scope("cancelled", "execution", async {
            measure("provider", "call", std::future::pending::<()>()).await;
        });
        assert!(tokio::time::timeout(Duration::from_millis(1), cancelled)
            .await
            .is_err());
        let error = scope("failed", "execution", async {
            measure("provider", "call", async {
                Err::<(), _>("not-logged-error")
            })
            .await
        })
        .await;
        assert_eq!(error, Err("not-logged-error"));
        measure("outside", "total", async {}).await;
    }
    .with_subscriber(capture.clone())
    .await;
    let events = capture.0.lock().unwrap();
    let reports: Vec<_> = events
        .iter()
        .filter(|event| event["message"] == "turn_latency")
        .collect();
    assert_eq!(reports.len(), 2);
    assert_eq!(
        reports[0]["measurements"]["timings"]["provider"]["call"]["interrupted"],
        1
    );
    assert_eq!(
        reports[1]["measurements"]["timings"]["provider"]["call"]["interrupted"],
        0
    );
    assert_eq!(
        reports[1]["measurements"]["timings"]["provider"]["call"]["count"],
        1
    );
    assert_eq!(reports[0]["level"], "INFO");
    assert_eq!(reports[0]["completed"], false);
    assert_eq!(reports[1]["completed"], true);
    if reports[1]["elapsed_us"].as_u64().unwrap() < 25_000 {
        assert_eq!(reports[1]["level"], "DEBUG");
    }
    assert!(!serde_json::to_string(&*events)
        .unwrap()
        .contains("not-logged-error"));
}

#[tokio::test]
async fn stages_stay_with_their_task_and_scope_across_nesting_and_spawn() {
    let capture = Capture::default();
    async {
        scope("outer", "execution", async {
            let outer = Stage::new("outer", "total");
            let escaped = scope("inner", "execution", async {
                measure("inner", "total", async {}).await;
                for (operation, phase) in [
                    ("zeta", "last"),
                    ("alpha", "second"),
                    ("zeta", "first"),
                    ("alpha", "first"),
                    ("alpha", "second"),
                ] {
                    measure(operation, phase, async {}).await;
                }
                drop(Stage::new("alpha", "second"));
                Stage::new("escaped", "total")
            })
            .await;
            drop(escaped);
            tokio::spawn(async {
                measure("unscoped_child", "total", async {}).await;
            })
            .await
            .unwrap();
            let subscriber = tracing::dispatcher::get_default(Clone::clone);
            tokio::spawn(
                scope("child", "execution", async {
                    measure("child", "total", async {}).await;
                })
                .with_subscriber(subscriber),
            )
            .await
            .unwrap();
            outer.finish();
        })
        .await;
    }
    .with_subscriber(capture.clone())
    .await;
    let events = capture.0.lock().unwrap();
    let outer = events
        .iter()
        .find(|event| event["run_id"] == "outer")
        .unwrap();
    assert_eq!(
        outer["measurements"]["timings"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["outer"]
    );
    assert_eq!(
        outer["measurements"]["timings"]["outer"]["total"]["count"],
        1
    );
    let inner = events
        .iter()
        .find(|event| event["run_id"] == "inner" && event["message"] == "turn_latency")
        .unwrap();
    let mut totals = json!({});
    for (operation, phases) in inner["measurements"]["timings"].as_object().unwrap() {
        for (phase, sample) in phases.as_object().unwrap() {
            totals[operation][phase] = json!([sample["count"], sample["interrupted"]]);
        }
    }
    assert_eq!(
        totals,
        json!({
            "alpha": {"first": [1, 0], "second": [3, 1]},
            "inner": {"total": [1, 0]},
            "zeta": {"first": [1, 0], "last": [1, 0]},
        })
    );
    let child = events
        .iter()
        .find(|event| event["run_id"] == "child")
        .unwrap();
    assert_eq!(
        child["measurements"]["timings"]["child"]["total"]["count"],
        1
    );
    assert!(!serde_json::to_string(&*events)
        .unwrap()
        .contains("unscoped_child"));
}
