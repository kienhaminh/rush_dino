//! `CloudExecutor`: executes Cloud-side tools (Sandbox, Browser, API, Files, MCP)
//! with panic isolation and configured per-tool timeouts.

use std::time::Duration;

use futures::FutureExt;
use rushdino_common::AppError;
use serde_json::Value;

use crate::{
    tool_call_metrics::{ToolFailure, NOT_CONFIGURED},
    tool_contract::{Tool, ToolContext},
};

pub(crate) struct CloudExecResult {
    pub output: String,
    pub is_error: bool,
    pub failure: Option<ToolFailure>,
}

pub(crate) async fn execute_cloud_tool(
    tool: &dyn Tool,
    ctx: &ToolContext,
    arguments: Value,
) -> CloudExecResult {
    let tool_name = tool.name();
    let execution =
        std::panic::AssertUnwindSafe(tool.execute_with_context(ctx, arguments)).catch_unwind();
    let finished = match tool.timeout() {
        Some(limit) => tokio::time::timeout(limit, execution)
            .await
            .map_err(|_| limit),
        None => Ok(execution.await),
    };

    match finished {
        Ok(Ok(Ok(value))) => CloudExecResult {
            output: value,
            is_error: false,
            failure: None,
        },
        Ok(Ok(Err(err))) => {
            let failure = ToolFailure::from_error(&err);
            let output = match err {
                AppError::ProviderFailed(failure) => failure.message,
                AppError::Refused {
                    code: NOT_CONFIGURED,
                    message,
                    ..
                } => message,
                err => err.to_string(),
            };
            CloudExecResult {
                output,
                is_error: true,
                failure: Some(failure),
            }
        }
        Ok(Err(panic)) => {
            let message = format!("`{tool_name}` panicked: {}", panic_message(&*panic));
            tracing::error!(tool = %tool_name, %message, "tool call panicked");
            CloudExecResult {
                output: message,
                is_error: true,
                failure: Some(ToolFailure::new("crashed", false)),
            }
        }
        Err(limit) => CloudExecResult {
            output: format!("`{tool_name}` did not finish within {}s", limit.as_secs()),
            is_error: true,
            failure: Some(ToolFailure::new("timeout", false)),
        },
    }
}

pub(crate) async fn execute_client_tool(
    tool: &dyn Tool,
    ctx: &ToolContext,
    arguments: Value,
    client_id: &str,
) -> CloudExecResult {
    let tool_name = tool.name();
    let timeout = tool.timeout().unwrap_or_else(|| Duration::from_secs(60));
    let execution =
        std::panic::AssertUnwindSafe(tool.execute_with_context(ctx, arguments)).catch_unwind();
    match tokio::time::timeout(timeout, execution).await {
        Ok(Ok(Ok(value))) => CloudExecResult {
            output: value,
            is_error: false,
            failure: None,
        },
        Ok(Ok(Err(err))) => {
            let failure = ToolFailure::from_error(&err);
            CloudExecResult {
                output: err.to_string(),
                is_error: true,
                failure: Some(failure),
            }
        }
        Ok(Err(panic)) => {
            let message = format!(
                "`{tool_name}` on client `{client_id}` panicked: {}",
                panic_message(&*panic)
            );
            tracing::error!(tool = %tool_name, client_id = %client_id, %message, "client tool panicked");
            CloudExecResult {
                output: message,
                is_error: true,
                failure: Some(ToolFailure::new("crashed", false)),
            }
        }
        Err(_) => CloudExecResult {
            output: format!(
                "`{tool_name}` on client `{client_id}` did not finish within {}s",
                timeout.as_secs()
            ),
            is_error: true,
            failure: Some(ToolFailure::new("timeout", false)),
        },
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the tool panicked".to_owned())
}
