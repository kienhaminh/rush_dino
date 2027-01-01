//! `rushdino chat` — sends a prompt to `/api/chat` and prints the assistant reply.
use rushdino_common::Result;
use serde_json::{Value, json};

use crate::{client::ApiClient, constants::CHAT_TIMEOUT};

pub async fn run(
    url_override: Option<&str>,
    message: Vec<String>,
    conversation: Option<String>,
) -> Result<()> {
    let text = message.join(" ");
    let mut payload = json!({ "message": text });
    if let Some(id) = conversation {
        payload["conversation_id"] = Value::String(id);
    }

    let client = ApiClient::from_config(url_override)?;
    let response = client
        .post_json("/api/chat", &payload, CHAT_TIMEOUT)
        .await?;
    if let Some(content) = response.get("content").and_then(Value::as_str) {
        println!("{content}");
    }
    Ok(())
}
