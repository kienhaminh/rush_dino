use async_trait::async_trait;
use serde_json::{json, Map, Value};

use rushdino_common::Result;

use crate::{
    system_broker::{
        InputRequestResult, InputRequestSpec, InputRequestStatus, SharedUserInputBroker,
    },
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
        let spec = prepare_spec(args)?;
        let request = input_request_for(ctx, spec.clone())?;
        let result = self.broker.request_user_input(request).await?;
        Ok(answer_for_bot(&spec, &result))
    }
}

/// What the bot reads back: the choice or choices picked, the user's own words when they
/// answered in the chat, or that they skipped the question.
pub(crate) fn answer_for_bot(spec: &InputRequestSpec, result: &InputRequestResult) -> Value {
    let field = spec.fields.first();
    let answer = result
        .values
        .as_ref()
        .zip(field)
        .and_then(|(values, field)| values.get(&field.name));
    let (InputRequestStatus::Submitted, Some(answer), Some(field)) =
        (&result.status, answer, field)
    else {
        return json!({ "status": "skipped" });
    };
    let is_choice = |text: &str| field.options.iter().any(|option| option.value == text);
    let mut out = Map::new();
    out.insert("status".to_owned(), json!("answered"));
    match answer {
        Value::Array(items) => {
            let texts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
            let picked: Vec<&str> = texts.iter().copied().filter(|t| is_choice(t)).collect();
            let typed: Vec<&str> = texts.iter().copied().filter(|t| !is_choice(t)).collect();
            out.insert("choices".to_owned(), json!(picked));
            if !typed.is_empty() {
                out.insert("reply".to_owned(), json!(typed.join("\n")));
            }
        }
        Value::String(text) if is_choice(text) => {
            out.insert("choice".to_owned(), json!(text));
        }
        other => {
            out.insert("reply".to_owned(), other.clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
#[path = "request_user_input_tests.rs"]
mod tests;
