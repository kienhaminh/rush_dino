//! Dispatch from the committed task queue, independently of chat inbox lanes.
use crate::{channels::ChannelPlatformRegistry, runtime_state::RuntimeState};
use rushdino_agent::{
    engine::task_runtime::subscribe,
    tasks::{DeliveryStatus, TaskStore},
};
use rushdino_common::Result;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

const MAX_JOBS: usize = 8;
const MAX_PER_BOT: usize = 2;

pub(crate) async fn run(
    runtime: Weak<RuntimeState>,
    platforms: Weak<ChannelPlatformRegistry>,
    stop: CancellationToken,
) {
    let mut changes = subscribe();
    let mut jobs = JoinSet::new();
    let mut active = HashMap::new();
    loop {
        let (Some(rt), Some(registry)) = (runtime.upgrade(), platforms.upgrade()) else {
            break;
        };
        let delay = match dispatch(&rt, &registry, &mut jobs, &mut active).await {
            Ok(d) => d,
            Err(error) => {
                tracing::warn!(%error,"Task dispatch failed");
                Duration::from_secs(5)
            }
        };
        drop(rt);
        drop(registry);
        tokio::select! {
          ()=stop.cancelled()=>break,
          _=changes.changed()=>(),
          ()=tokio::time::sleep(delay)=>(),
          Some(joined)=jobs.join_next_with_id(),if !jobs.is_empty()=>{
            match joined{
              Ok((id,output))=>{active.remove(&id);if let Err(error)=output{tracing::warn!(%error,"Task worker stopped");}},
              Err(error)=>{active.remove(&error.id());tracing::error!(%error,"Task worker exited unexpectedly");}
            }
          }
        }
    }
    jobs.shutdown().await;
}

async fn dispatch(
    rt: &RuntimeState,
    platforms: &Arc<ChannelPlatformRegistry>,
    jobs: &mut JoinSet<Result<()>>,
    active: &mut HashMap<tokio::task::Id, String>,
) -> Result<Duration> {
    let store = TaskStore::new(rt.pool());
    let now = chrono::Utc::now().timestamp();
    if store.next_wake().await?.is_some_and(|t| t <= now) {
        store.expire().await?;
    }
    let Ok(engine) = rt.engine() else {
        return Ok(Duration::from_secs(10));
    };
    if let Err(error) = engine.deliver_saved_files().await {
        tracing::warn!(%error, "Could not publish confirmed Desktop saves");
    }
    for d in store.pending_deliveries().await? {
        if jobs.len().saturating_sub(active.len()) >= 2 {
            break;
        }
        let Some(d) = store.claim_delivery(&d.delivery_id).await? else {
            continue;
        };
        let store = store.clone();
        let engine = engine.clone();
        let platforms = platforms.clone();
        let pool = rt.pool();
        jobs.spawn(async move {
            let status = match d.origin.channel.as_str() {
                "desktop" | "group" => match engine.deliver_local_task(&d).await {
                    Ok(()) => DeliveryStatus::Sent,
                    Err(error) => {
                        tracing::warn!(%error,"Task destination unavailable");
                        DeliveryStatus::Blocked
                    }
                },
                "channel" | "telegram_dm" => {
                    crate::channels::deliver_task(&platforms, &pool, &d).await
                }
                _ => DeliveryStatus::Blocked,
            };
            store.finish_delivery(&d.delivery_id, status).await
        });
    }
    let at_capacity = |active: &HashMap<tokio::task::Id, String>, bot: &str| {
        active.values().filter(|id| *id == bot).count() >= MAX_PER_BOT
    };
    for t in store.ready_reviews().await? {
        if active.len() >= MAX_JOBS {
            break;
        }
        let Some(bot) = t.reviewer_bot_id else {
            continue;
        };
        if at_capacity(active, &bot) {
            continue;
        }
        if let Some(task) = store.claim_review(&t.task_id, t.revision).await? {
            let engine = engine.clone();
            let handle = jobs.spawn(async move { engine.execute_task_review(&task).await });
            active.insert(handle.id(), bot);
        }
    }
    for t in store.ready().await? {
        if active.len() >= MAX_JOBS {
            break;
        }
        if at_capacity(active, &t.assignee_bot_id) {
            continue;
        }
        if let Some(lease) = store.claim(&t.task_id, t.revision).await? {
            let engine = engine.clone();
            let handle = jobs.spawn(async move { engine.execute_task(&lease).await });
            active.insert(handle.id(), t.assignee_bot_id);
        }
    }
    // Recover missed notifications without spending a model turn.
    let seconds = store
        .next_wake()
        .await?
        .map_or(60, |at| at.saturating_sub(now).clamp(1, 60));
    Ok(Duration::from_secs(seconds.unsigned_abs()))
}
