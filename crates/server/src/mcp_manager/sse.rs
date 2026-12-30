use bytes::Bytes;
use futures::StreamExt;

/// Wraps a streaming reqwest response and parses Server-Sent Events.
pub(super) struct SseReader {
    stream:
        Box<dyn futures::Stream<Item = std::result::Result<Bytes, reqwest::Error>> + Unpin + Send>,
    buffer: Vec<u8>,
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
            buffer: Vec::new(),
        }
    }

    /// Read bytes until a complete SSE event (terminated by `\n\n` or `\r\n\r\n`) is found.
    /// Returns event data or `None` on stream end.
    pub(super) async fn next_event(&mut self) -> anyhow::Result<Option<String>> {
        loop {
            if let Some((pos, delim_len)) = find_event_boundary(&self.buffer) {
                let raw_bytes: Vec<u8> = self.buffer.drain(..pos).collect();
                self.buffer.drain(..delim_len);
                let raw = std::str::from_utf8(&raw_bytes)
                    .map_err(|e| anyhow::anyhow!("SSE non-UTF8 event: {e}"))?;

                let mut data = String::new();

                for line in raw.lines() {
                    if let Some(val) = line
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
                    return Ok(Some(data));
                }
                continue;
            }

            match self.stream.next().await {
                None => return Ok(None),
                Some(Err(e)) => return Err(anyhow::anyhow!("SSE stream error: {e}")),
                Some(Ok(chunk)) => {
                    self.buffer.extend_from_slice(&chunk);
                }
            }
        }
    }
}

fn find_event_boundary(buf: &[u8]) -> Option<(usize, usize)> {
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|p| (p, 2));
    let crlf = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| (p, 4));
    match (lf, crlf) {
        (Some((a, la)), Some((b, lb))) => Some(if a <= b { (a, la) } else { (b, lb) }),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn handles_split_utf8_chunks_and_crlf_delimiters() {
        // Multi-byte UTF-8 character 'é' (0xC3 0xA9) split across two network chunks,
        // followed by a CRLF-terminated second event.
        let chunks = vec![
            Ok(Bytes::from_static(
                b"event: message\r\ndata: {\"txt\":\"caf",
            )),
            Ok(Bytes::from_static(b"\xc3")),
            Ok(Bytes::from_static(b"\xa9\"}\r\n\r\ndata: second\n\n")),
        ];
        let mut reader = SseReader::new(futures::stream::iter(chunks));

        let first = reader.next_event().await.unwrap().unwrap();
        assert_eq!(first, "{\"txt\":\"café\"}");

        let second = reader.next_event().await.unwrap().unwrap();
        assert_eq!(second, "second");

        assert!(reader.next_event().await.unwrap().is_none());
    }
}
