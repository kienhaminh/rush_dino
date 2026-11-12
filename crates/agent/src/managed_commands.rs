//! Private managed-mutation intents live outside the compactable ReAct transcript.
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

use rushdino_common::{
    commands::{CommandRequest, CommandResult, CommandStatus, Recovery},
    AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{approval_checkpoint as checkpoint, caller::Caller};

const LEDGER: &str = "managed_commands";

struct ManagedRoot {
    frame: Value,
    iteration: u64,
}

tokio::task_local! { static ROOT: Mutex<ManagedRoot>; }

/// Bind evidence ownership without installing an approval/shell continuation scope.
/// Existing recoverable Main frames remain the owner when one is already installed.
/// A saved frame is evidence, not permission to restart this independent owner.
pub async fn scope<T>(
    run_id: &str,
    pool: Arc<sqlx::SqlitePool>,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    if checkpoint::current().is_some() || ROOT.try_with(|_| ()).is_ok() {
        return future.await;
    }
    let saved = checkpoint::ApprovalCheckpointStore::new(pool.clone())
        .chain_for_run(run_id)
        .await?;
    if saved.is_some() {
        // Project inbox recovery can race approval recovery during engine startup.
        // Never let that race convert an evidence-only marker into a fresh tool loop.
        return Err(AppError::Agent(
            "managed command owner has saved evidence but no authorized continuation".into(),
        ));
    }
    let frame = serde_json::json!({"run_id": run_id});
    ROOT.scope(
        Mutex::new(ManagedRoot {
            frame,
            iteration: 0,
        }),
        checkpoint::bind_pool(pool, future),
    )
    .await
}

fn current() -> Option<Value> {
    checkpoint::current().or_else(|| {
        ROOT.try_with(|root| {
            root.lock()
                .expect("managed command lock poisoned")
                .frame
                .clone()
        })
        .ok()
    })
}

fn update(frame: Value) -> bool {
    if checkpoint::current().is_some() {
        checkpoint::update(frame)
    } else {
        ROOT.try_with(|root| root.lock().expect("managed command lock poisoned").frame = frame)
            .is_ok()
    }
}

/// ReAct updates the ephemeral batch identity, not the managed-only durable marker.
pub(crate) fn set_iteration(iteration: usize) {
    let _ = ROOT.try_with(|root| {
        root.lock()
            .expect("managed command lock poisoned")
            .iteration = iteration as u64
    });
}

/// Stable broker fallback input in either durable scope; no model-selected text.
pub fn call_identity() -> Option<(String, u64, String)> {
    let frame = current()?;
    let iteration = if checkpoint::current().is_some() {
        frame["react"]["iteration"].as_u64().unwrap_or(0)
    } else {
        ROOT.try_with(|root| {
            root.lock()
                .expect("managed command lock poisoned")
                .iteration
        })
        .ok()?
    };
    Some((
        frame["run_id"].as_str()?.to_owned(),
        iteration,
        checkpoint::call_key()?,
    ))
}

#[derive(Clone, Serialize, Deserialize)]
struct Intent {
    request: CommandRequest,
    caller: Caller,
    calls: Vec<String>,
    #[serde(default)]
    revision: u64,
    status: CommandStatus,
    resource_handle: Option<String>,
    recovery: Recovery,
}

/// An allowlisted model projection, never a request body or command receipt.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCommand {
    pub command_id: String,
    pub request_id: String,
    pub target: Option<String>,
    pub last_status: CommandStatus,
    pub resource_handle: Option<String>,
    pub recovery: Recovery,
}

fn managed(request: &CommandRequest) -> bool {
    matches!(
        request.command_id.as_str(),
        "task.create"
            | "task.update"
            | "task.delete"
            | "task.start"
            | "task.resume"
            | "task.cancel"
            | "run.start"
    )
}

fn unavailable() -> AppError {
    AppError::Agent("managed command requires a durable root checkpoint and call identity".into())
}

fn conflict() -> AppError {
    AppError::Conflict("request_content_conflict".into())
}

fn intents(frame: &Value) -> Result<Vec<Intent>> {
    frame.get(LEDGER).map_or_else(
        || Ok(Vec::new()),
        |value| {
            serde_json::from_value(value.clone())
                .map_err(|_| AppError::Agent("invalid managed command checkpoint".into()))
        },
    )
}

fn context() -> Result<(Value, String)> {
    let frame = current().ok_or_else(unavailable)?;
    // Child frames are discarded when their parent advances its tool batch. Until the
    // checkpoint API supports root edits, refusing these mutations is the safe fallback.
    if frame.get("__parent").is_some()
        || frame["run_id"].as_str().is_none_or(str::is_empty)
        || checkpoint::bound_pool().is_none()
    {
        return Err(unavailable());
    }
    let (_, iteration, key) = call_identity().ok_or_else(unavailable)?;
    if key.is_empty() {
        return Err(unavailable());
    }
    // Tool ordinals restart each batch; they are not a turn-wide call identity alone.
    let call = serde_json::json!([iteration, key]).to_string();
    Ok((frame, call))
}

async fn persist(mut frame: Value, intents: &[Intent]) -> Result<()> {
    let previous = frame.get(LEDGER).cloned();
    let attempted = serde_json::to_value(intents)
        .map_err(|_| AppError::Agent("cannot serialize managed command checkpoint".into()))?;
    frame[LEDGER] = attempted.clone();
    if !update(frame.clone()) {
        return Err(unavailable());
    }
    let flushed = if checkpoint::current().is_some() {
        checkpoint::flush().await
    } else {
        let pool = checkpoint::bound_pool().ok_or_else(unavailable)?;
        let run_id = frame["run_id"].as_str().ok_or_else(unavailable)?;
        checkpoint::ApprovalCheckpointStore::new(pool)
            .save_chain(run_id, &frame)
            .await
    };
    if let Err(error) = flushed {
        if let Some(mut current) = current() {
            if current.get(LEDGER) == Some(&attempted) {
                match previous {
                    Some(previous) => current[LEDGER] = previous,
                    None => {
                        if let Some(object) = current.as_object_mut() {
                            object.remove(LEDGER);
                        }
                    }
                }
                update(current);
            }
        }
        return Err(error);
    }
    let pool = checkpoint::bound_pool().ok_or_else(unavailable)?;
    let frame = current().ok_or_else(unavailable)?;
    let run_id = frame["run_id"].as_str().ok_or_else(unavailable)?;
    if let Some(saved) = checkpoint::ApprovalCheckpointStore::new(pool)
        .chain_for_run(run_id)
        .await?
    {
        let mut current = current().ok_or_else(unavailable)?;
        if let Some(ledger) = merge_ledger(&current, &saved)? {
            current[LEDGER] = ledger;
            update(current);
        }
    }
    Ok(())
}

/// Merge independently of frame generations: a sibling's newer transcript does not
/// own another mutation's identity or outcome. Validate before mutating either frame.
pub(crate) fn merge_ledger(existing: &Value, incoming: &Value) -> Result<Option<Value>> {
    if existing.get(LEDGER).is_none() && incoming.get(LEDGER).is_none() {
        return Ok(None);
    }
    let mut merged: Vec<Intent> = Vec::new();
    for next in intents(existing)?.into_iter().chain(intents(incoming)?) {
        for previous in &merged {
            if (previous.request.request_id == next.request.request_id
                || previous.calls.iter().any(|call| next.calls.contains(call)))
                && (previous.request != next.request || previous.caller != next.caller)
            {
                return Err(conflict());
            }
        }
        if let Some(previous) = merged
            .iter_mut()
            .find(|saved| saved.request == next.request)
        {
            if previous
                .resource_handle
                .as_ref()
                .zip(next.resource_handle.as_ref())
                .is_some_and(|(saved, next)| saved != next)
                || (previous.revision == next.revision
                    && (previous.status != next.status || previous.recovery != next.recovery))
            {
                return Err(conflict());
            }
            let mut calls = previous.calls.clone();
            for call in &next.calls {
                if !calls.contains(call) {
                    calls.push(call.clone());
                }
            }
            let handle = previous
                .resource_handle
                .clone()
                .or_else(|| next.resource_handle.clone());
            if next.revision > previous.revision {
                *previous = next;
            }
            previous.calls = calls;
            previous.resource_handle = handle;
        } else {
            merged.push(next);
        }
    }
    serde_json::to_value(merged)
        .map(Some)
        .map_err(|_| AppError::Agent("cannot serialize managed command checkpoint".into()))
}

/// Strip execution continuations at turn cleanup, retaining only unresolved evidence.
pub(crate) fn unresolved_checkpoint(run_id: &str, frame: &Value) -> Result<Option<Value>> {
    if !frame.is_object() {
        return Err(AppError::Agent("invalid managed command checkpoint".into()));
    }
    let ledger = merge_ledger(&serde_json::json!({}), frame)?;
    let validated =
        serde_json::json!({"managed_commands": ledger.unwrap_or_else(|| serde_json::json!([]))});
    let unresolved: Vec<_> = intents(&validated)?
        .into_iter()
        .filter(|intent| {
            matches!(
                intent.status,
                CommandStatus::Accepted | CommandStatus::Unknown
            )
        })
        .collect();
    Ok((!unresolved.is_empty()).then(|| {
        serde_json::json!({
            "run_id": run_id,
            "managed_commands": unresolved,
        })
    }))
}

/// Save canonical intent before dispatch. The broker supplies the stable request ID,
/// deriving its fallback deterministically from the checkpoint call identity, never text.
/// Non-managed commands pass through. Missing durable context fails closed, including
/// nested frames; there is no in-memory or fabricated-run fallback.
pub async fn prepare(caller: &Caller, request: CommandRequest) -> Result<CommandRequest> {
    if !managed(&request) {
        return Ok(request);
    }
    if request.request_id.trim().is_empty() || caller.actor.is_empty() || caller.delegated() {
        return Err(unavailable());
    }
    let (frame, call) = context()?;
    if caller.run.as_deref() != frame["run_id"].as_str() {
        return Err(unavailable());
    }
    let mut saved = intents(&frame)?;
    let mut identity = caller.clone();
    identity.trace = None;
    identity.span = None;
    for intent in &saved {
        if (intent.request.request_id == request.request_id || intent.calls.contains(&call))
            && (intent.request != request || intent.caller != identity)
        {
            return Err(conflict());
        }
    }
    if let Some(intent) = saved
        .iter_mut()
        .find(|intent| intent.request.request_id == request.request_id)
    {
        if !intent.calls.contains(&call) {
            intent.calls.push(call);
        }
    } else {
        saved.push(Intent {
            request: request.clone(),
            caller: identity,
            calls: vec![call],
            revision: 0,
            // A crash after this write cannot prove whether dispatch happened.
            status: CommandStatus::Unknown,
            resource_handle: None,
            recovery: Recovery::InspectState,
        });
    }
    persist(frame, &saved).await?;
    Ok(request)
}

/// Persist the dispatch outcome and its resource owner, without putting the receipt
/// into model context. A persistence failure after dispatch must not cause a new ID.
pub async fn settle(request: &CommandRequest, result: &CommandResult) -> Result<()> {
    if !managed(request) {
        return Ok(());
    }
    let (frame, call) = context()?;
    if result.command_id.as_deref() != Some(request.command_id.as_str())
        || result.request_id.as_deref() != Some(request.request_id.as_str())
        || result.contract_version != Some(request.contract_version)
        || result.protocol_version != request.protocol_version
    {
        return Err(conflict());
    }
    let mut saved = intents(&frame)?;
    let intent = saved
        .iter_mut()
        .find(|intent| intent.request == *request && intent.calls.contains(&call))
        .ok_or_else(conflict)?;
    intent.revision = intent.revision.checked_add(1).ok_or_else(conflict)?;
    intent.status = result.status;
    intent.recovery = result.error.as_ref().map_or_else(
        || match result.status {
            CommandStatus::Accepted => Recovery::Wait,
            CommandStatus::Unknown | CommandStatus::Failed => Recovery::InspectState,
            CommandStatus::Succeeded => Recovery::ReturnToReasoning,
        },
        |error| error.recovery,
    );
    let handle = result
        .data
        .get("id")
        .or_else(|| result.data.get("run").and_then(|run| run.get("id")))
        .and_then(Value::as_str);
    if let Some(handle) = handle {
        if intent
            .resource_handle
            .as_deref()
            .is_some_and(|saved| saved != handle)
        {
            return Err(conflict());
        }
        intent.resource_handle = Some(handle.to_owned());
    }
    persist(frame, &saved).await
}

/// Rebuild from execution state, not conversation messages, on each model request.
pub fn pending_projection() -> Result<Vec<PendingCommand>> {
    let Some(mut frame) = current() else {
        return Ok(Vec::new());
    };
    while let Some(parent) = frame.get("__parent").cloned() {
        frame = parent;
    }
    Ok(intents(&frame)?
        .into_iter()
        .filter(|intent| {
            matches!(
                intent.status,
                CommandStatus::Accepted | CommandStatus::Unknown
            )
        })
        .map(|intent| PendingCommand {
            command_id: intent.request.command_id,
            request_id: intent.request.request_id,
            target: ["id", "conversationId", "sessionId", "projectId"]
                .into_iter()
                .find_map(|key| intent.request.arguments.get(key).and_then(Value::as_str))
                .map(str::to_owned),
            last_status: intent.status,
            resource_handle: intent.resource_handle,
            recovery: intent.recovery,
        })
        .collect())
}

#[cfg(test)]
#[path = "managed_commands_tests.rs"]
mod tests;
