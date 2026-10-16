//! Bounded, cancellation-safe JSONL framing for external processes.
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

const MAX_FRAME_BYTES: usize = 1024 * 1024;

pub(super) struct JsonLines<R> {
    reader: BufReader<R>,
    frame: Vec<u8>,
    oversized: bool,
}

impl<R: AsyncRead + Unpin> JsonLines<R> {
    pub(super) fn new(reader: R) -> Self {
        Self {
            reader: BufReader::new(reader),
            frame: Vec::new(),
            oversized: false,
        }
    }

    pub(super) async fn next(&mut self) -> std::io::Result<Option<Result<serde_json::Value, ()>>> {
        loop {
            let bytes = self.reader.fill_buf().await?;
            if bytes.is_empty() {
                return if self.frame.is_empty() && !self.oversized {
                    Ok(None)
                } else {
                    Ok(Some(self.take()))
                };
            }
            let newline = bytes.iter().position(|b| *b == b'\n');
            let consumed = newline.map_or(bytes.len(), |n| n + 1);
            if !self.oversized {
                if self.frame.len() + consumed > MAX_FRAME_BYTES {
                    self.frame.clear();
                    self.oversized = true;
                } else {
                    self.frame.extend_from_slice(&bytes[..consumed]);
                }
            }
            self.reader.consume(consumed);
            if newline.is_some() {
                return Ok(Some(self.take()));
            }
        }
    }

    fn take(&mut self) -> Result<serde_json::Value, ()> {
        let result = if self.oversized {
            Err(())
        } else {
            serde_json::from_slice(&self.frame).map_err(|_| ())
        };
        self.frame.clear();
        self.oversized = false;
        result
    }
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
