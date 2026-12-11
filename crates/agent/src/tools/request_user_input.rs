use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::{
    system_broker::SharedUserInputBroker,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    user_input::{input_request_for, prepare_spec, UserInputAsk},
};

pub struct RequestUserInputTool {
    broker: SharedUserInputBroker,
}

impl RequestUserInputTool {
    pub fn new(broker: SharedUserInputBroker) -> Self {
        Self { broker }
    }
}

pub type RequestUserInputArgs = UserInputAsk;

#[async_trait]
impl TypedTool for RequestUserInputTool {
    type Args = RequestUserInputArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "request_user_input"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("request_user_input", ToolCategory::Registered)
    }

    fn description(&self) -> &str {
        "Ask the workspace user for informational input through a question or form, pause the current run, and resume when they respond. Forms collect data only and do not grant permissions."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let request = input_request_for(ctx, prepare_spec(args)?)?;
        let result = self.broker.request_user_input(request).await?;

        Ok(json!(result))
    }
}

#[cfg(test)]
#[path = "request_user_input_tests.rs"]
mod tests;
