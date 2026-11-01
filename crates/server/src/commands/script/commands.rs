//! `exec.script`: stores the source and input as immutable task artifacts,
//! then starts a fresh worker domain. The handle returns at once; the
//! outcome is read through `execution.get` and `execution.wait`.
use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::commands::{
    artifact::{reference, Encoding, NewArtifact},
    parse_arguments,
    process::commands::{fenced, task_deadline},
    process::{Launch, ScriptIntent},
    task::task_not_found,
    CommandHandler, Invocation,
};

const SOURCE_MAX: u64 = 64 * 1024;
const TIMEOUT_DEFAULT_MS: u64 = 5 * 60 * 1000;
const TIMEOUT_MAX_MS: u64 = 30 * 60 * 1000;
const CPU_MAX_MS: u64 = 10_000;
const MEMORY_MIN: u64 = 1024 * 1024;
const MEMORY_MAX: u64 = 64 * 1024 * 1024;
const CALLS_MAX: u64 = 64;
const OUTPUT_MAX: u64 = 32 * 1024;

pub(crate) struct Script;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScriptArgs {
    source: Option<String>,
    source_artifact_id: Option<String>,
    #[serde(default)]
    input: Value,
    limits: Option<LimitArgs>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LimitArgs {
    timeout_ms: Option<u64>,
    cpu_ms: Option<u64>,
    memory_bytes: Option<u64>,
    max_calls: Option<u64>,
    output_bytes: Option<u64>,
}

fn bounded(name: &str, value: Option<u64>, range: (u64, u64)) -> Result<u64, CommandError> {
    let value = value.unwrap_or(range.1);
    if (range.0..=range.1).contains(&value) {
        Ok(value)
    } else {
        Err(CommandError::invalid(format!(
            "limits.{name} must be {}-{}; limits can only be lowered",
            range.0, range.1
        )))
    }
}

fn source_limit(size: u64) -> CommandError {
    CommandError::new(
        ErrorCode::LimitExceeded,
        format!("the script source is {size} bytes; the limit is {SOURCE_MAX}"),
    )
    .with_details(json!({"limit": "source", "max": SOURCE_MAX, "sizeBytes": size}))
}

#[async_trait]
impl CommandHandler for Script {
    fn command_id(&self) -> &'static str {
        "exec.script"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn execution_id(&self, data: &Value) -> Option<String> {
        data["executionId"].as_str().map(str::to_owned)
    }

    fn artifacts(&self, data: &Value) -> Vec<Value> {
        [&data["source"], &data["input"]]
            .into_iter()
            .filter(|r| r.is_object())
            .cloned()
            .collect()
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: ScriptArgs = parse_arguments(arguments)?;
        let given = args.limits.unwrap_or_default();
        let limits = json!({
            "cpuMs": bounded("cpuMs", given.cpu_ms, (1, CPU_MAX_MS))?,
            "memoryBytes": bounded("memoryBytes", given.memory_bytes, (MEMORY_MIN, MEMORY_MAX))?,
            "maxCalls": bounded("maxCalls", given.max_calls, (1, CALLS_MAX))?,
            "outputBytes": bounded("outputBytes", given.output_bytes, (1, OUTPUT_MAX))?,
        });
        let timeout_ms = given.timeout_ms.unwrap_or(TIMEOUT_DEFAULT_MS);
        if !(1..=TIMEOUT_MAX_MS).contains(&timeout_ms) {
            return Err(CommandError::invalid(format!(
                "limits.timeoutMs must be 1-{TIMEOUT_MAX_MS}"
            )));
        }
        let task = call.task.ok_or_else(|| task_not_found("none"))?;
        if call.runtime.kill_switch.engaged() {
            return Err(CommandError::new(
                ErrorCode::Halted,
                "the kill switch is engaged; no script is started until the operator releases it",
            ));
        }
        let (Some(invocation), Some((request_id, digest))) = (call.invocation_id, call.request)
        else {
            return Err(task_not_found("none"));
        };
        let source = match (args.source, args.source_artifact_id) {
            (Some(source), None) => {
                if source.len() as u64 > SOURCE_MAX {
                    return Err(source_limit(source.len() as u64));
                }
                let stored = call
                    .artifacts
                    .put_execution_input(NewArtifact {
                        task,
                        invocation_id: invocation,
                        producer: "exec.script",
                        bytes: source.into_bytes(),
                        mime_type: "text/javascript",
                        encoding: Encoding::Utf8,
                        display_name: Some("script source"),
                    })
                    .await?;
                reference(&stored.row)
            }
            (None, Some(id)) => {
                let artifact = call.artifacts.owned(&task.task_id, &id).await?;
                if artifact.size > SOURCE_MAX {
                    return Err(source_limit(artifact.size));
                }
                let bytes = call
                    .artifacts
                    .read_range(&artifact, 0, usize::try_from(artifact.size).unwrap_or(0))
                    .await?;
                if std::str::from_utf8(&bytes).is_err() {
                    return Err(CommandError::new(
                        ErrorCode::InvalidEncoding,
                        "the source artifact is not UTF-8 text",
                    ));
                }
                if call
                    .artifacts
                    .redactor()
                    .contains_credential_or_task_token(&bytes)
                {
                    return Err(CommandError::new(
                        ErrorCode::InvalidArguments,
                        "script source or input contains a configured secret and cannot be persisted",
                    ));
                }
                reference(&artifact.row)
            }
            _ => {
                return Err(CommandError::invalid(
                    "give exactly one of source or sourceArtifactId",
                ));
            }
        };
        let input = call
            .artifacts
            .put_execution_input(NewArtifact {
                task,
                invocation_id: invocation,
                producer: "exec.script",
                bytes: args.input.to_string().into_bytes(),
                mime_type: "application/json",
                encoding: Encoding::Utf8,
                display_name: Some("script input"),
            })
            .await?;
        let input = reference(&input.row);
        let task_deadline = task_deadline(call, task).await?;
        let mut data = call
            .processes
            .launch(
                task,
                invocation,
                (request_id, digest),
                "",
                &Launch {
                    workspace: std::path::PathBuf::new(),
                    cwd: std::path::PathBuf::new(),
                    relative_cwd: String::new(),
                    argv: Vec::new(),
                    env: std::collections::BTreeMap::new(),
                    timeout_ms,
                    session: false,
                    task_deadline,
                    script: Some(ScriptIntent {
                        source_artifact_id: source["artifactId"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        source_sha256: source["sha256"].as_str().unwrap_or_default().to_owned(),
                        input_artifact_id: input["artifactId"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        limits: limits.clone(),
                    }),
                    outputs: None,
                },
            )
            .await?;
        if let Some(id) = data["executionId"].as_str() {
            if let Some(reason) = fenced(call, task).await {
                call.processes.stop(&task.task_id, id, reason, None).await?;
            }
        }
        if let Some(data) = data.as_object_mut() {
            data.remove("sessionId");
        }
        data["source"] = source;
        data["input"] = input;
        if let Some(limits) = limits.as_object() {
            for (key, value) in limits {
                data["limits"][key] = value.clone();
            }
        }
        data["limits"]["sourceBytes"] = json!(SOURCE_MAX);
        Ok(data)
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
