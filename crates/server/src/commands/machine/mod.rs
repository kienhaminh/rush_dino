//! `machine.status` and `machine.cleanup`: the host behind the desktop
//! Machine page. Cleanup is operator-only and limited to allowlisted caches.
mod cache_dirs;
mod host;

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{parse_arguments, CommandHandler, Invocation};

pub(super) struct Status;
pub(super) struct Cleanup;

#[async_trait]
impl CommandHandler for Status {
    fn command_id(&self) -> &'static str {
        "machine.status"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        if arguments.as_object().is_none_or(|a| !a.is_empty()) {
            return Err(CommandError::invalid("machine.status takes no arguments"));
        }
        let home = call.runtime.machine_home.clone();
        let targets = cache_dirs::TARGETS.iter().map(|target| {
            let home = home.clone();
            tokio::task::spawn_blocking(move || {
                cache_dirs::status(&home, target, cache_dirs::STATUS_WALK)
            })
        });
        let probes = tokio::task::spawn_blocking({
            let home = home.clone();
            move || {
                (
                    host::host(),
                    host::memory(),
                    host::disk(&home),
                    host::processes(),
                )
            }
        });
        let targets = futures::future::join_all(targets).await;
        let (host, memory, disk, processes) = probes.await.map_err(failed)?;
        Ok(json!({
            "collectedAt": chrono::Utc::now().to_rfc3339(),
            "host": host,
            "memory": memory,
            "disk": disk,
            "processes": processes,
            "cleanupTargets": targets.into_iter().collect::<Result<Vec<_>, _>>().map_err(failed)?,
        }))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CleanupArgs {
    target_id: String,
}

#[async_trait]
impl CommandHandler for Cleanup {
    fn command_id(&self) -> &'static str {
        "machine.cleanup"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: CleanupArgs = parse_arguments(arguments)?;
        let target = cache_dirs::find(&args.target_id).ok_or_else(|| {
            CommandError::invalid(format!("unknown targetId {:?}", args.target_id))
        })?;
        let home = call.runtime.machine_home.clone();
        tokio::task::spawn_blocking(move || cache_dirs::empty(&home, target))
            .await
            .map_err(failed)?
    }
}

fn failed(error: tokio::task::JoinError) -> CommandError {
    CommandError::new(ErrorCode::ExecutionFailed, error.to_string())
}
