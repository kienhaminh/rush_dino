//! `approval.request`, `approval.get` and the operator's `approval.resolve`.
use async_trait::async_trait;
use rushdino_common::commands::CommandError;
use serde::Deserialize;
use serde_json::Value;

use super::{parse_arguments, CommandHandler, Invocation};

fn pending(data: &Value) -> bool {
    data["state"] == "pending"
}

pub struct Request;

#[async_trait]
impl CommandHandler for Request {
    fn command_id(&self) -> &'static str {
        "approval.request"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        call.approvals
            .request(call, parse_arguments(arguments)?)
            .await
    }

    fn needs_admission(&self) -> bool {
        false
    }

    fn awaiting_approval(&self, data: &Value) -> bool {
        pending(data)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetArgs {
    approval_id: String,
}

pub struct Get;

#[async_trait]
impl CommandHandler for Get {
    fn command_id(&self) -> &'static str {
        "approval.get"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: GetArgs = parse_arguments(arguments)?;
        call.approvals.get(call, &args.approval_id).await
    }
}

pub struct Resolve;

#[async_trait]
impl CommandHandler for Resolve {
    fn command_id(&self) -> &'static str {
        "approval.resolve"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        call.approvals.resolve(call, arguments).await
    }

    fn replayed(&self, data: &Value) -> bool {
        data["replayed"] == true
    }
}
