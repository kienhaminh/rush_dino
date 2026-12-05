use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::client::ApiError;

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);

/// Local loopback listener waiting for a single OpenRouter OAuth browser redirect.
pub struct OpenRouterCallbackListener {
    port: u16,
    listener: TcpListener,
}

impl OpenRouterCallbackListener {
    pub async fn bind() -> Result<Self, ApiError> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        let port = listener
            .local_addr()
            .map_err(|e| ApiError::new(e.to_string(), None, None))?
            .port();
        Ok(Self { port, listener })
    }

    pub fn callback_url(&self) -> String {
        format!("http://localhost:{}/openrouter/callback", self.port)
    }

    pub async fn wait_for_redirect(
        self,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<Option<String>, ApiError> {
        let accept = tokio::select! {
            _ = &mut cancel_rx => return Ok(None),
            res = tokio::time::timeout(CALLBACK_TIMEOUT, self.listener.accept()) => res
                .map_err(|_| ApiError::new("OpenRouter OAuth timed out waiting for callback.", None, None))?
                .map_err(|e| ApiError::new(e.to_string(), None, None))?,
        };

        let (mut stream, _) = accept;
        let mut buf = vec![0u8; 4096];
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        let req_text = String::from_utf8_lossy(&buf[..n]);
        let req_path = req_text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/openrouter/callback");

        let redirect_url = format!("http://localhost:{}{}", self.port, req_path);
        let has_error_or_missing_code = {
            let query = req_path.split_once('?').map(|(_, q)| q).unwrap_or("");
            let mut has_err = false;
            let mut has_code = false;
            for pair in query.split('&') {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                if k.trim() == "error" && !v.trim().is_empty() {
                    has_err = true;
                } else if k.trim() == "code" && !v.trim().is_empty() {
                    has_code = true;
                }
            }
            has_err || !has_code
        };

        let (status_line, body_html) = if has_error_or_missing_code {
            (
                "400 Bad Request",
                "<!doctype html><html><body><p>OpenRouter authorization was cancelled or denied. You can close this tab and return to RushDino.</p></body></html>",
            )
        } else {
            (
                "200 OK",
                "<!doctype html><html><body><p>OpenRouter connected. You can close this tab and return to RushDino.</p></body></html>",
            )
        };
        let http_resp = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_html}",
            body_html.len()
        );
        let _ = stream.write_all(http_resp.as_bytes()).await;

        Ok(Some(redirect_url))
    }
}
