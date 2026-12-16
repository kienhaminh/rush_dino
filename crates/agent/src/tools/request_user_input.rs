use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::{
    system_broker::SharedUserInputBroker,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    user_input::{input_request_for, prepare_spec, supports_user_input, UserInputAsk},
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

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::REQUEST_USER_INPUT;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        supports_user_input(ctx)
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
