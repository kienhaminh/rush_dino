//! Nightly fixed-schedule dreaming loop (server local time) and manual trigger entry point.
use chrono::{DateTime, Local, Timelike};
use rushdino_agent::{
    dreaming::{DreamConfig, DreamRun, DreamRunner, DreamStatus},
    trace::TraceScope,
};
use rushdino_common::Result;

use crate::{
    constants::{DREAM_LOCAL_HOUR, DREAM_SCHEDULE_POLL_INTERVAL},
    state::AppState,
};

/// Returns `true` when the nightly schedule should fire: at or after `target_hour` in server
/// local time and not yet completed/skipped on the same local calendar day.
pub fn is_due(now_local: DateTime<Local>, target_hour: u32, ran_today: bool) -> bool {
    !ran_today && now_local.hour() >= target_hour
}

/// Runs one dream consolidation cycle immediately, serialized by `state.dream_lock`.
pub async fn run_now(state: &AppState) -> Result<DreamRun> {
    let _guard = state.dream_lock.lock().await;
    let dream_choice = state.providers.config().dream_model_choice;
    let resolved = match dream_choice.as_ref() {
        Some(choice) => state
            .providers
            .resolve_for_bot(Some(&choice.profile_id), Some(&choice.model), None)
            .or_else(|_| state.providers.resolve_for_bot(None, None, None))?,
        None => state.providers.resolve_for_bot(None, None, None)?,
    };
    let runner = DreamRunner::new(state.store.clone(), state.memory.clone());
    let config = DreamConfig {
        model: resolved.model_name,
        context_window: resolved.context_window,
        ..DreamConfig::default()
    };
    let trace = TraceScope::start(
        state.traces.clone(),
        "dream",
        crate::constants::MAIN_BOT_ID,
        None,
        None,
    )
    .await
    .ok();
    let result = if let Some(t) = &trace {
        let traced_model = t.wrap_model(
            resolved.client.clone(),
            resolved.provider_label.clone(),
            config.model.clone(),
        );
        runner
            .run(&traced_model, &config, Some(&state.shutdown))
            .await
    } else {
        runner
            .run(resolved.client.as_ref(), &config, Some(&state.shutdown))
            .await
    };
    if let Some(t) = trace {
        match &result {
            Ok(run) if run.status == DreamStatus::Skipped => t.discard().await,
            Ok(run) => t.finish_ok(run.summary.as_deref()).await,
            Err(err) => t.finish_err(&err.to_string(), Some("dream_error")).await,
        }
    }
    result
}

/// Starts the background loop that runs dreaming once per night at `DREAM_LOCAL_HOUR` local time
/// over finished sessions. Exits promptly on `state.shutdown`.
pub fn start_dreamer(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(DREAM_SCHEDULE_POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = state.shutdown.cancelled() => break,
                _ = interval.tick() => {
                    maybe_run(&state).await;
                }
            }
        }
    });
}

async fn maybe_run(state: &AppState) {
    if !state.chat_ready() {
        return;
    }
    let now_local = Local::now();
    let ran_today = match state.dreams.ran_on_local_date(now_local.date_naive()).await {
        Ok(ran) => ran,
        Err(err) => {
            tracing::warn!(error = %err, "failed to check nightly dream schedule");
            return;
        }
    };
    if !is_due(now_local, DREAM_LOCAL_HOUR, ran_today) {
        return;
    }
    match run_now(state).await {
        Ok(run) => tracing::info!(
            dream_id = %run.id,
            status = %run.status,
            episodes = run.episodes_processed,
            rules = run.rules_upserted,
            pruned = run.memories_pruned,
            "nightly dream cycle finished"
        ),
        Err(err) => tracing::warn!(error = %err, "nightly dream cycle failed"),
    }
}
