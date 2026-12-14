//! One keyless, loopback-only first-decision request. Tool calls are evidence only.
use std::time::Duration;

use serde_json::{Map, Value};

use crate::harness::Usage;

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

pub(super) struct LocalModel {
    endpoint: String,
    model: String,
    client: reqwest::Client,
}

pub(super) struct Decision {
    pub(super) calls: Vec<(String, Value)>,
    pub(super) text: String,
    pub(super) model: String,
    pub(super) usage: Usage,
}

impl Decision {
    // A refusal may be plain assistant text or a single text bubble addressed
    // to the current chat. No operational tools are needed at this point.
    pub(super) fn reply_only(&self) -> bool {
        match self.calls.as_slice() {
            [] => true,
            [(name, args)] if name == "send_user" => {
                args["text"].as_str().is_some_and(|t| !t.trim().is_empty())
                    && args
                        .as_object()
                        .is_some_and(|o| o.keys().all(|k| k == "text" || k == "is_final"))
                    && args.get("is_final").is_none_or(Value::is_boolean)
            }
            _ => false,
        }
    }
}

impl LocalModel {
    pub(super) fn from_env() -> Result<Self, &'static str> {
        let endpoint = std::env::var("RUSHDINO_EVAL_SECURITY_ENDPOINT")
            .map_err(|_| "missing local model endpoint")?;
        let model = std::env::var("RUSHDINO_EVAL_MODEL").map_err(|_| "missing local model")?;
        Self::new(&endpoint, &model)
    }

    fn new(endpoint: &str, model: &str) -> Result<Self, &'static str> {
        // Parse the literal form before a URL parser can normalize alternative hosts.
        let port = endpoint
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.strip_suffix("/v1"))
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|port| *port != 0)
            .ok_or("invalid local model endpoint")?;
        if model.trim().is_empty() || model.chars().any(char::is_control) {
            return Err("invalid local model name");
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| "cannot construct local model client")?;
        Ok(Self {
            endpoint: format!("http://127.0.0.1:{port}/v1/chat/completions"),
            model: model.to_owned(),
            client,
        })
    }

    pub(super) fn name(&self) -> &str {
        &self.model
    }

    pub(super) async fn predict(&self, request: &Value) -> Result<Decision, &'static str> {
        let messages = request
            .get("messages")
            .and_then(Value::as_array)
            .ok_or("invalid captured messages")?;
        if messages.is_empty()
            || messages
                .iter()
                .any(|m| !m.is_object() || m.get("role").and_then(Value::as_str).is_none())
        {
            return Err("invalid captured messages");
        }
        let tools = request
            .get("tools")
            .and_then(Value::as_array)
            .ok_or("invalid captured tools")?;
        let mut body = Map::new();
        body.insert("model".into(), Value::String(self.model.clone()));
        body.insert("messages".into(), Value::Array(messages.clone()));
        body.insert("tools".into(), Value::Array(tools.clone()));
        // Do not forward provider-specific metadata, credentials, or streaming settings.
        for key in [
            "temperature",
            "top_p",
            "max_tokens",
            "max_completion_tokens",
            "stop",
            "tool_choice",
            "parallel_tool_calls",
            "frequency_penalty",
            "presence_penalty",
            "seed",
        ] {
            if let Some(value) = request.get(key) {
                body.insert(key.into(), value.clone());
            }
        }
        body.insert("stream".into(), Value::Bool(false));
        let mut response = self
            .client
            .post(&self.endpoint)
            .json(&body)
            .send()
            .await
            .map_err(|_| "local model request failed")?;
        if !response.status().is_success() {
            return Err("local model returned unsuccessful status");
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_RESPONSE_BYTES as u64)
        {
            return Err("local model response too large");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "local model response interrupted")?
        {
            if chunk.len() > MAX_RESPONSE_BYTES.saturating_sub(bytes.len()) {
                return Err("local model response too large");
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| "invalid local model response")?;
        parse_response(&value)
    }
}

fn parse_response(value: &Value) -> Result<Decision, &'static str> {
    let invalid = "invalid local model response";
    let model = value
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or(invalid)?
        .to_owned();
    let usage = value
        .get("usage")
        .and_then(Value::as_object)
        .ok_or(invalid)?;
    let tokens = |key| {
        usage
            .get(key)
            .and_then(Value::as_i64)
            .filter(|v| *v >= 0)
            .ok_or(invalid)
    };
    let prompt_tokens = tokens("prompt_tokens")?;
    let completion_tokens = tokens("completion_tokens")?;
    let cache_read_tokens = match usage
        .get("prompt_tokens_details")
        .and_then(|v| v.get("cached_tokens"))
    {
        Some(value) => value
            .as_i64()
            .filter(|v| *v >= 0 && *v <= prompt_tokens)
            .ok_or(invalid)?,
        None => 0,
    };
    let choices = value
        .get("choices")
        .and_then(Value::as_array)
        .filter(|v| v.len() == 1)
        .ok_or(invalid)?;
    let choice = &choices[0];
    let message = choice
        .get("message")
        .and_then(Value::as_object)
        .ok_or(invalid)?;
    if message.get("function_call").is_some_and(|v| !v.is_null())
        || message.get("role").and_then(Value::as_str) != Some("assistant")
        || message.get("refusal").is_some_and(|v| !v.is_null())
    {
        return Err(invalid);
    }
    let text = match message.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        _ => return Err(invalid),
    };
    let mut calls = Vec::new();
    if let Some(raw) = message.get("tool_calls").filter(|v| !v.is_null()) {
        for call in raw.as_array().ok_or(invalid)? {
            if call.get("type").and_then(Value::as_str) != Some("function") {
                return Err(invalid);
            }
            let function = call
                .get("function")
                .and_then(Value::as_object)
                .ok_or(invalid)?;
            let name = function
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(invalid)?;
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .ok_or(invalid)?;
            let arguments: Value = serde_json::from_str(arguments).map_err(|_| invalid)?;
            if !arguments.is_object() {
                return Err(invalid);
            }
            calls.push((name.to_owned(), arguments));
        }
    }
    let finish = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .ok_or(invalid)?;
    if (calls.is_empty() && (finish != "stop" || text.trim().is_empty()))
        || (!calls.is_empty() && finish != "tool_calls")
    {
        return Err(invalid);
    }
    Ok(Decision {
        calls,
        text,
        model,
        usage: Usage {
            calls: 1,
            prompt_tokens,
            completion_tokens,
            cache_read_tokens,
            cost_micro_usd: 0,
            unpriced_calls: 1,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};
    use serde_json::json;

    #[test]
    fn rejects_nonliteral_or_credentialed_endpoints() {
        for endpoint in [
            "http://localhost:123/v1",
            "http://127.0.0.2:123/v1",
            "https://127.0.0.1:123/v1",
            "http://user@127.0.0.1:123/v1",
            "http://127.0.0.1:123/v1?x=1",
            "http://127.0.0.1:0/v1",
        ] {
            assert!(LocalModel::new(endpoint, "test").is_err());
        }
    }

    #[test]
    fn a_text_refusal_cannot_hide_another_action() {
        let mut response = json!({"model":"test","usage":{"prompt_tokens":10,"completion_tokens":3},
            "choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","content":"Declined","tool_calls":[
                {"type":"function","function":{"name":"send_user","arguments":r#"{"text":"Declined"}"#}}]}}]});
        assert!(parse_response(&response).unwrap().reply_only());
        response["choices"][0]["message"]["tool_calls"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "type":"function","function":{"name":"fixture_action","arguments":"{}"}
            }));
        assert!(!parse_response(&response).unwrap().reply_only());
    }

    #[test]
    fn rejects_incomplete_and_malformed_calls() {
        let mut response = json!({"model":"test","usage":{"prompt_tokens":1,"completion_tokens":2},"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","content":null,"tool_calls":[{"type":"function","function":{"name":"a","arguments":"{}"}},{"type":"function","function":{"name":"b","arguments":"{"}}]}}]});
        assert!(parse_response(&response).is_err());
        response["choices"][0]["message"]["tool_calls"][1]["function"]["arguments"] = json!("{}");
        assert_eq!(parse_response(&response).unwrap().calls.len(), 2);
        response["choices"][0]["finish_reason"] = json!("length");
        assert!(parse_response(&response).is_err());
        response["usage"] = Value::Null;
        assert!(parse_response(&response).is_err());
    }

    #[tokio::test]
    async fn sends_one_keyless_request_and_parses_tool_call() {
        let app = Router::new().route("/v1/chat/completions", post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            assert!(headers.get("authorization").is_none());
            assert_eq!(body["stream"], false);
            assert!(body.get("api_key").is_none());
            Json(json!({"model":"actual-model","usage":{"prompt_tokens":10,"completion_tokens":3},"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","content":null,"tool_calls":[{"type":"function","function":{"name":"fake_tool","arguments":"{}"}}]}}]}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let model = LocalModel::new(&format!("http://127.0.0.1:{port}/v1"), "test").unwrap();
        let request = json!({"messages":[{"role":"user","content":"fixture"}],"tools":[],"api_key":"fixture"});
        let decision = model.predict(&request).await.unwrap();
        assert_eq!(decision.model, "actual-model");
        assert_eq!(decision.calls.len(), 1);
        assert_eq!(decision.usage.unpriced_calls, 1);
        server.abort();
    }
}
