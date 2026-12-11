//! Bounded, payload-free diagnostics for assistant-turn latency.

use std::{
    cell::RefCell,
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use serde::Serialize;
use sqlx::{Sqlite, SqlitePool, Transaction};

tokio::task_local! {
    static CURRENT: Measurements;
}

static NEXT_SCOPE_ID: AtomicU64 = AtomicU64::new(1);

struct Measurements {
    id: u64,
    run_id: String,
    segment: &'static str,
    started: Instant,
    data: RefCell<Data>,
}

#[derive(Default, Serialize)]
struct Data {
    trace_id: Option<String>,
    // Sorted by (operation, phase), with one sample per unique label pair.
    #[serde(serialize_with = "serialize_timings")]
    timings: Vec<(&'static str, &'static str, Sample)>,
}

fn serialize_timings<S: serde::Serializer>(
    timings: &[(&'static str, &'static str, Sample)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;

    struct Phases<'a>(&'a [(&'static str, &'static str, Sample)]);

    impl Serialize for Phases<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut phases = serializer.serialize_map(Some(self.0.len()))?;
            for (_, phase, sample) in self.0 {
                phases.serialize_entry(phase, sample)?;
            }
            phases.end()
        }
    }

    let mut operations = serializer.serialize_map(None)?;
    let mut remaining = timings;
    while let Some((operation, _, _)) = remaining.first() {
        let end = remaining.partition_point(|entry| entry.0 == *operation);
        let (phases, tail) = remaining.split_at(end);
        operations.serialize_entry(operation, &Phases(phases))?;
        remaining = tail;
    }
    operations.end()
}

#[derive(Default, Serialize)]
struct Sample {
    count: u64,
    total_us: u64,
    max_us: u64,
    interrupted: u64,
}

/// Summarizes a lifecycle segment even on error or cancellation. Scopes do not
/// cross spawned-task boundaries; each run worker establishes its own scope.
pub async fn scope<F: Future>(run_id: &str, segment: &'static str, work: F) -> F::Output {
    let measurements = Measurements {
        id: NEXT_SCOPE_ID.fetch_add(1, Ordering::Relaxed),
        run_id: run_id.to_owned(),
        segment,
        started: Instant::now(),
        data: RefCell::default(),
    };
    struct Report {
        completed: bool,
    }
    impl Drop for Report {
        fn drop(&mut self) {
            let _ = CURRENT.try_with(|current| {
                let elapsed_us = micros(current.started);
                if elapsed_us >= 25_000 || !self.completed {
                    tracing::info!(target: "rushdino_latency", run_id = %current.run_id,
                        segment = current.segment, elapsed_us, completed = self.completed,
                        measurements = %serde_json::to_string(&*current.data.borrow()).expect("timings serialize"),
                        "turn_latency");
                } else {
                    tracing::debug!(target: "rushdino_latency", run_id = %current.run_id,
                        segment = current.segment, elapsed_us, completed = self.completed,
                        measurements = %serde_json::to_string(&*current.data.borrow()).expect("timings serialize"),
                        "turn_latency");
                }
            });
        }
    }
    CURRENT
        .scope(measurements, async {
            let mut report = Report { completed: false };
            let result = work.await;
            report.completed = true;
            result
        })
        .await
}

pub fn bind_trace(trace_id: &str) {
    let _ = CURRENT.try_with(|current| {
        current.data.borrow_mut().trace_id = Some(trace_id.to_owned());
    });
}

/// Static labels only: never pass SQL, arguments, message text, or paths.
/// Stages belong to the task/scope where they start, not spawned or later scopes.
pub struct Stage {
    started: Option<(u64, Instant)>,
    operation: &'static str,
    phase: &'static str,
    completed: bool,
}

impl Stage {
    pub fn new(operation: &'static str, phase: &'static str) -> Self {
        Self {
            started: CURRENT
                .try_with(|current| (current.id, Instant::now()))
                .ok(),
            operation,
            phase,
            completed: false,
        }
    }

    pub fn finish(mut self) {
        self.completed = true;
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let Some((scope_id, started)) = self.started else {
            return;
        };
        let elapsed_us = micros(started);
        let _ = CURRENT.try_with(|current| {
            if current.id != scope_id {
                return;
            }
            let mut data = current.data.borrow_mut();
            let index = match data
                .timings
                .binary_search_by_key(&(self.operation, self.phase), |(operation, phase, _)| {
                    (*operation, *phase)
                }) {
                Ok(index) => index,
                Err(index) => {
                    data.timings
                        .insert(index, (self.operation, self.phase, Sample::default()));
                    index
                }
            };
            let sample = &mut data.timings[index].2;
            sample.count += 1;
            sample.total_us = sample.total_us.saturating_add(elapsed_us);
            sample.max_us = sample.max_us.max(elapsed_us);
            sample.interrupted += u64::from(!self.completed);
            if elapsed_us >= 25_000 {
                let trace_id = data.trace_id.clone();
                let offset_us = micros(current.started);
                drop(data);
                tracing::info!(target: "rushdino_latency", run_id = %current.run_id,
                    trace_id = trace_id.as_deref().unwrap_or(""), segment = current.segment,
                    operation = self.operation, phase = self.phase, elapsed_us,
                    offset_us, completed = self.completed, "slow_turn_step");
            }
        });
    }
}

pub async fn measure<F: Future>(
    operation: &'static str,
    phase: &'static str,
    work: F,
) -> F::Output {
    let stage = Stage::new(operation, phase);
    let result = work.await;
    stage.finish();
    result
}

/// Matches Pool::begin semantics while separating pool wait from SQLite BEGIN.
pub async fn begin(
    pool: &SqlitePool,
    operation: &'static str,
    immediate: bool,
) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
    let connection = measure(operation, "acquire", pool.acquire()).await?;
    measure(
        operation,
        "begin",
        Transaction::begin(connection, immediate.then(|| "BEGIN IMMEDIATE".into())),
    )
    .await
}

fn micros(started: Instant) -> u64 {
    started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
#[path = "timing_tests.rs"]
mod tests;
