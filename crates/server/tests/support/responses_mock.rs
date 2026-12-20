//! Adapts Responses requests to existing Chat Completions test handlers.
use std::collections::BTreeMap;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::MethodRouter,
    Router,
};
use serde_json::{json, Map, Value};

const MAX_BODY: usize = 16 * 1024 * 1024;

pub fn routes<S>(handler: MethodRouter<S>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    routes_with_models(handler, &["gpt-6.2-sol", "gpt-6.2-astra"])
}

pub fn routes_with_models<S>(handler: MethodRouter<S>, ids: &[&str]) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    let models = ids
        .iter()
        .map(|id| json!({"slug":id,"visibility":"list"}))
        .collect::<Vec<_>>();
    Router::new()
        .route(
            "/v1/models",
            axum::routing::get(move || async move { axum::Json(json!({"models":models})) }),
        )
        .route("/v1/chat/completions", handler.clone())
        .route(
            "/v1/responses",
            handler.route_layer(middleware::from_fn(adapt)),
        )
}

async fn adapt(request: Request<Body>, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let converted = async {
        let bytes = to_bytes(body, MAX_BODY).await.map_err(|e| e.to_string())?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        convert_request(body)
    }
    .await;
    let body = match converted {
        Ok(body) => body,
        Err(error) => return (StatusCode::BAD_REQUEST, error).into_response(),
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    let response = next
        .run(Request::from_parts(parts, Body::from(body.to_string())))
        .await;
    if !response.status().is_success() {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let converted = match to_bytes(body, MAX_BODY).await {
        Ok(bytes) => convert_stream(&bytes),
        Err(error) => Err(error.to_string()),
    };
    match converted {
        Ok(body) => {
            parts.headers.remove(header::CONTENT_LENGTH);
            parts
                .headers
                .insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
            Response::from_parts(parts, Body::from(body))
        }
        Err(error) => (StatusCode::BAD_GATEWAY, error).into_response(),
    }
}

fn content_text(value: &Value) -> Result<String, String> {
    if let Some(text) = value.as_str() {
        return Ok(text.to_owned());
    }
    let parts = value
        .as_array()
        .ok_or("message content is not text or an array")?;
    let mut text = String::new();
    for part in parts {
        match part["type"].as_str() {
            Some("input_text" | "output_text" | "text") => {
                text.push_str(part["text"].as_str().ok_or("text part has no text")?)
            }
            other => return Err(format!("unsupported message content: {other:?}")),
        }
    }
    Ok(text)
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("missing string field {key}"))
}

fn convert_request(body: Value) -> Result<Value, String> {
    let object = body.as_object().ok_or("request must be an object")?;
    let input = object
        .get("input")
        .and_then(Value::as_array)
        .ok_or("input must be an array")?;
    let mut messages: Vec<Value> = Vec::new();
    if let Some(instructions) = object.get("instructions") {
        if !instructions.is_null() {
            messages.push(json!({"role": "system", "content": content_text(instructions)?}));
        }
    }
    for item in input {
        match item.get("type").and_then(Value::as_str) {
            Some("function_call") => {
                let call = json!({"id": field(item, "call_id")?, "type": "function", "function": {
                    "name": field(item, "name")?, "arguments": field(item, "arguments")?
                }});
                if messages
                    .last()
                    .is_none_or(|message| message["role"] != "assistant")
                {
                    messages.push(json!({"role": "assistant", "content": null, "tool_calls": []}));
                }
                let last = messages.last_mut().unwrap();
                if last.get("tool_calls").is_none() {
                    last["tool_calls"] = json!([]);
                }
                last["tool_calls"].as_array_mut().unwrap().push(call);
            }
            Some("function_call_output") => {
                let call_id = field(item, "call_id")?;
                let content = match item.get("output") {
                    Some(Value::String(text)) => json!(text),
                    Some(Value::Array(parts)) => {
                        let mut converted = Vec::with_capacity(parts.len());
                        for part in parts {
                            match part["type"].as_str() {
                                Some("input_text" | "output_text" | "text") => {
                                    converted.push(json!({
                                        "type": "text",
                                        "text": field(part, "text")?,
                                    }));
                                }
                                Some("input_image") => {
                                    converted.push(json!({
                                        "type": "image_url",
                                        "image_url": {
                                            "url": field(part, "image_url")?,
                                        },
                                    }));
                                }
                                other => {
                                    return Err(format!("unsupported tool output part: {other:?}"));
                                }
                            }
                        }
                        Value::Array(converted)
                    }
                    _ => return Err("missing string or array field output".into()),
                };
                messages.push(json!({"role": "tool", "tool_call_id": call_id, "content": content}));
            }
            Some("message") | None => {
                let role = field(item, "role")?;
                if !matches!(role, "system" | "developer" | "user" | "assistant") {
                    return Err(format!("unsupported message role: {role}"));
                }
                let raw_content = item.get("content").ok_or("message has no content")?;
                let has_media = raw_content.as_array().is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|p| matches!(p["type"].as_str(), Some("input_image" | "input_file")))
                });
                let content = if role == "assistant" {
                    json!([{"type": "text", "text": content_text(raw_content)?}])
                } else if has_media {
                    let parts = raw_content.as_array().unwrap();
                    let mut converted = Vec::with_capacity(parts.len());
                    for part in parts {
                        match part["type"].as_str() {
                            Some("input_text" | "output_text" | "text") => {
                                converted.push(json!({
                                    "type": "text",
                                    "text": field(part, "text")?,
                                }));
                            }
                            Some("input_image") => {
                                converted.push(json!({
                                    "type": "image_url",
                                    "image_url": { "url": field(part, "image_url")? },
                                }));
                            }
                            Some("input_file") => {
                                converted.push(json!({
                                    "type": "file",
                                    "file": {
                                        "filename": part["filename"],
                                        "file_data": field(part, "file_data")?,
                                    },
                                }));
                            }
                            other => {
                                return Err(format!("unsupported message content: {other:?}"));
                            }
                        }
                    }
                    Value::Array(converted)
                } else {
                    json!(content_text(raw_content)?)
                };
                messages.push(json!({"role": role, "content": content}));
            }
            other => return Err(format!("unsupported Responses input type: {other:?}")),
        }
    }
    let mut result = Map::new();
    for name in [
        "model",
        "stream",
        "temperature",
        "prompt_cache_key",
        "tool_choice",
    ] {
        if let Some(value) = object.get(name) {
            result.insert(name.to_owned(), value.clone());
        }
    }
    if let Some(value) = object.get("max_output_tokens") {
        result.insert("max_tokens".into(), value.clone());
    }
    if let Some(reasoning) = object.get("reasoning") {
        if let Some(effort) = reasoning.get("effort") {
            result.insert("reasoning_effort".into(), effort.clone());
        }
    }
    if let Some(tools) = object.get("tools") {
        let tools = tools.as_array().ok_or("tools must be an array")?;
        let mut converted = Vec::new();
        for tool in tools {
            if tool["type"] != "function" {
                return Err("unsupported Responses tool type".into());
            }
            let mut function = Map::new();
            for key in ["name", "description", "parameters", "strict"] {
                if let Some(value) = tool.get(key) {
                    function.insert(key.into(), value.clone());
                }
            }
            if !function.contains_key("name") {
                return Err("function tool has no name".into());
            }
            converted.push(json!({"type": "function", "function": function}));
        }
        result.insert("tools".into(), json!(converted));
    }
    result.insert("messages".into(), json!(messages));
    Ok(Value::Object(result))
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    arguments: String,
}

fn emit(output: &mut String, event: Value) {
    output.push_str("data: ");
    output.push_str(&event.to_string());
    output.push_str("\n\n");
}

fn convert_stream(bytes: &[u8]) -> Result<String, String> {
    let input = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let mut output = String::new();
    let nonce = uuid::Uuid::new_v4().simple();
    let mut calls: BTreeMap<u64, Call> = BTreeMap::new();
    let mut usage = Value::Null;
    let mut finished = false;
    let mut length = false;
    for line in input.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            finished = true;
            continue;
        }
        let chunk: Value =
            serde_json::from_str(data).map_err(|e| format!("invalid mock SSE: {e}"))?;
        if let Some(error) = chunk.get("error") {
            emit(
                &mut output,
                json!({"type": "error", "code": error["code"].as_str().unwrap_or("mock_error"), "message": error["message"].as_str().unwrap_or("mock stream error")}),
            );
            return Ok(output);
        }
        if let Some(value) = chunk.get("usage").filter(|v| !v.is_null()) {
            usage = value.clone();
        }
        let choices = chunk
            .get("choices")
            .and_then(Value::as_array)
            .ok_or("mock SSE has no choices")?;
        for choice in choices {
            if let Some(reason) = choice["finish_reason"].as_str() {
                if !matches!(reason, "stop" | "tool_calls" | "length") {
                    return Err(format!("unsupported mock finish reason: {reason}"));
                }
                finished = true;
                length |= reason == "length";
            }
            let delta = choice
                .get("delta")
                .and_then(Value::as_object)
                .ok_or("mock choice has no object delta")?;
            for (key, value) in delta {
                if !matches!(
                    key.as_str(),
                    "role" | "content" | "tool_calls" | "refusal" | "reasoning_content"
                ) {
                    return Err(format!("unsupported mock delta field: {key}"));
                }
                if key != "tool_calls" && !value.is_null() && !value.is_string() {
                    return Err(format!("mock delta {key} is not a string"));
                }
            }
            if let Some(text) = delta.get("content").and_then(Value::as_str) {
                emit(
                    &mut output,
                    json!({"type": "response.output_text.delta", "delta": text}),
                );
            }
            if let Some(text) = delta.get("refusal").and_then(Value::as_str) {
                emit(
                    &mut output,
                    json!({"type": "response.refusal.delta", "delta": text}),
                );
            }
            if let Some(text) = delta.get("reasoning_content").and_then(Value::as_str) {
                emit(
                    &mut output,
                    json!({"type": "response.reasoning_summary_text.delta", "delta": text}),
                );
            }
            if let Some(tool_calls) = delta.get("tool_calls").filter(|value| !value.is_null()) {
                for tool in tool_calls.as_array().ok_or("tool_calls must be an array")? {
                    let index = tool["index"].as_u64().ok_or("tool call has no index")?;
                    let call = calls.entry(index).or_default();
                    if let Some(id) = tool["id"].as_str() {
                        call.id.push_str(id);
                    }
                    if let Some(name) = tool.pointer("/function/name").and_then(Value::as_str) {
                        call.name.push_str(name);
                    }
                    if let Some(args) = tool.pointer("/function/arguments").and_then(Value::as_str)
                    {
                        call.arguments.push_str(args);
                    }
                }
            }
        }
    }
    if !finished {
        return Err("mock SSE ended without completion".into());
    }
    for (index, call) in calls {
        if call.name.is_empty() {
            return Err("mock tool call has no name".into());
        }
        let call_id = if call.id.is_empty() {
            format!("call_mock_{nonce}_{index}")
        } else {
            call.id
        };
        let item_id = format!("fc_mock_{nonce}_{index}");
        emit(
            &mut output,
            json!({"type": "response.output_item.added", "item": {"type": "function_call", "id": item_id, "call_id": call_id, "name": call.name, "arguments": ""}}),
        );
        emit(
            &mut output,
            json!({"type": "response.function_call_arguments.delta", "item_id": item_id, "delta": call.arguments}),
        );
        emit(
            &mut output,
            json!({"type": "response.output_item.done", "item": {"type": "function_call", "id": item_id, "call_id": call_id, "name": call.name, "arguments": call.arguments}}),
        );
    }
    let mut response = json!({"usage": {"input_tokens": usage["prompt_tokens"].as_u64().unwrap_or(0), "output_tokens": usage["completion_tokens"].as_u64().unwrap_or(0)}});
    if let Some(cached) = usage.pointer("/prompt_tokens_details/cached_tokens") {
        response["usage"]["input_tokens_details"] = json!({"cached_tokens": cached});
    }
    if length {
        response["status"] = json!("incomplete");
        response["incomplete_details"] = json!({"reason": "max_output_tokens"});
    }
    emit(
        &mut output,
        json!({"type": if length { "response.incomplete" } else { "response.completed" }, "response": response}),
    );
    Ok(output)
}

fn user_parts(request: &Value) -> impl Iterator<Item = &Value> {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_array())
        .flatten()
}

pub fn has_user_png(request: &Value) -> bool {
    user_parts(request).any(|part| {
        part["type"] == "image_url"
            && part["image_url"]["url"]
                .as_str()
                .is_some_and(|url| url.starts_with("data:image/png;base64,"))
    })
}

pub fn has_user_pdf(request: &Value) -> bool {
    user_parts(request).any(|part| {
        part["type"] == "file"
            && part["file"]["file_data"]
                .as_str()
                .is_some_and(|data| data.starts_with("data:application/pdf;base64,"))
    })
}
