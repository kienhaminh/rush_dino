use bytes::Bytes;
use futures::StreamExt;
use serde_json::Value;

/// Wraps a streaming reqwest response and parses Server-Sent Events.
pub(super) struct SseReader {
    stream:
        Box<dyn futures::Stream<Item = std::result::Result<Bytes, reqwest::Error>> + Unpin + Send>,
    buffer: String,
}

impl SseReader {
    pub(super) fn new(
        stream: impl futures::Stream<Item = std::result::Result<Bytes, reqwest::Error>>
            + Unpin
            + Send
            + 'static,
    ) -> Self {
        Self {
            stream: Box::new(stream),
            buffer: String::new(),
        }
    }

    /// Read bytes until a complete SSE event (terminated by `\n\n`) is found.
    /// Returns `(event_type, data)` or `None` on stream end.
    pub(super) async fn next_event(&mut self) -> anyhow::Result<Option<(String, String)>> {
        loop {
            // Try to extract a complete event from the buffer first
            if let Some(pos) = self.buffer.find("\n\n") {
                let raw = self.buffer[..pos].to_owned();
                self.buffer.drain(..pos + 2);

                let mut event_type = String::from("message");
                let mut data = String::new();

                for line in raw.lines() {
                    if let Some(val) = line.strip_prefix("event:") {
                        event_type = val.trim().to_owned();
                    } else if let Some(val) = line
                        .strip_prefix("data: ")
                        .or_else(|| line.strip_prefix("data:"))
                    {
                        if !data.is_empty() {
                            data.push('\n');
                        }
                        data.push_str(val.trim_end());
                    }
                }

                if !data.is_empty() {
                    return Ok(Some((event_type, data)));
                }
                // empty data — keep reading
                continue;
            }

            // Need more bytes
            match self.stream.next().await {
                None => return Ok(None),
                Some(Err(e)) => return Err(anyhow::anyhow!("SSE stream error: {e}")),
                Some(Ok(chunk)) => {
                    let chunk: Bytes = chunk;
                    let text = std::str::from_utf8(&chunk)
                        .map_err(|e| anyhow::anyhow!("SSE non-UTF8 chunk: {e}"))?;
                    self.buffer.push_str(text);
                }
            }
        }
    }

    /// Block until an SSE event whose JSON payload contains `"id": <id>` arrives.
    /// Returns the full parsed JSON value of the event data.
    pub(super) async fn wait_for_id(&mut self, id: u64) -> anyhow::Result<Value> {
        loop {
            match self.next_event().await? {
                None => {
                    return Err(anyhow::anyhow!(
                        "SSE stream closed before receiving id={id}"
                    ));
                }
                Some((_evt, data)) => {
                    let v = match serde_json::from_str::<Value>(&data) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    if v.get("id").and_then(|x| x.as_u64()) == Some(id) {
                        return Ok(v);
                    }
                    // Otherwise keep reading — might be an out-of-order or notification event
                }
            }
        }
    }
}
