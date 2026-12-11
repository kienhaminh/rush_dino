//! The address on this computer a browser sign-in comes back to (RFC 8252 loopback redirect).
//! The desktop passes the whole URL on to the server, which may run on another computer.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use crate::client::ApiError;

const CALLBACK_PATH: &str = "/callback";
const READ_LIMIT: usize = 8 * 1024;

/// Listens on `127.0.0.1` for one sign-in redirect.
pub struct LoopbackRedirect {
    port: u16,
    listener: TcpListener,
}

impl LoopbackRedirect {
    pub async fn bind() -> Result<Self, ApiError> {
        Self::bind_port(0).await
    }

    pub(super) async fn bind_port(port: u16) -> Result<Self, ApiError> {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.map_err(|e| {
            ApiError::new(format!("Could not listen for the sign-in: {e}"), None, None)
        })?;
        let port = listener
            .local_addr()
            .map_err(|e| ApiError::new(e.to_string(), None, None))?
            .port();
        Ok(Self { port, listener })
    }

    /// The `redirect_uri` the server puts in the sign-in URL.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}{CALLBACK_PATH}", self.port)
    }

    /// Waits for the browser to come back and returns the URL it came back to. `None` when
    /// cancelled. Other requests (such as a favicon) get a 404 and the wait goes on.
    pub async fn wait(
        self,
        mut cancel: oneshot::Receiver<()>,
        timeout: Duration,
    ) -> Result<Option<String>, ApiError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let (stream, _) = tokio::select! {
                _ = &mut cancel => return Ok(None),
                accepted = tokio::time::timeout_at(deadline, self.listener.accept()) => accepted
                    .map_err(|_| ApiError::new("The sign-in timed out. Start it again.", None, None))?
                    .map_err(|e| ApiError::new(e.to_string(), None, None))?,
            };
            if let Some(url) = self.answer(stream).await {
                return Ok(Some(url));
            }
        }
    }

    /// Answers one connection; the redirect URL when it was the sign-in coming back.
    async fn answer(&self, mut stream: TcpStream) -> Option<String> {
        let mut buf = vec![0u8; READ_LIMIT];
        let mut read = 0;
        // The request line and headers end with a blank line; the browser sends no body.
        while read < buf.len() {
            let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf[read..]))
                .await
                .ok()?
                .ok()?;
            if n == 0 {
                break;
            }
            read += n;
            if buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let request = String::from_utf8_lossy(&buf[..read]);
        let target = request
            .lines()
            .next()
            .and_then(|line| {
                let mut parts = line.split_whitespace();
                (parts.next() == Some("GET")).then(|| parts.next())?
            })
            .unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != CALLBACK_PATH || query.is_empty() {
            respond(&mut stream, "404 Not Found", "Not found.").await;
            return None;
        }
        let failed = query.split('&').any(|pair| pair.starts_with("error="));
        let body = if failed {
            "The sign-in did not go through. You can close this tab and return to RushDino."
        } else {
            "RushDino got the sign-in. You can close this tab and return to RushDino."
        };
        respond(&mut stream, "200 OK", body).await;
        Some(format!("http://127.0.0.1:{}{target}", self.port))
    }
}

async fn respond(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>RushDino</title></head><body style=\"font-family:system-ui;margin:48px\"><p>{text}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream
            .write_all(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    #[tokio::test]
    async fn returns_the_redirect_after_ignoring_other_requests() {
        let listener = LoopbackRedirect::bind().await.unwrap();
        let port = listener.port;
        assert_eq!(
            listener.redirect_uri(),
            format!("http://127.0.0.1:{port}/callback")
        );
        let (_cancel_tx, cancel) = oneshot::channel();
        let waiting = tokio::spawn(listener.wait(cancel, Duration::from_secs(10)));

        // A connection that sends nothing, then a favicon, then the sign-in.
        drop(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        assert!(get(port, "/favicon.ico").await.starts_with("HTTP/1.1 404"));
        let answer = get(
            port,
            "/callback?code=abc&state=xyz&iss=https%3A%2F%2Fissuer",
        )
        .await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.contains("RushDino got the sign-in"));

        let url = waiting.await.unwrap().unwrap().unwrap();
        assert_eq!(
            url,
            format!("http://127.0.0.1:{port}/callback?code=abc&state=xyz&iss=https%3A%2F%2Fissuer")
        );
    }

    #[tokio::test]
    async fn a_refusal_is_passed_on_and_cancelling_stops_waiting() {
        let listener = LoopbackRedirect::bind().await.unwrap();
        let port = listener.port;
        let (_cancel_tx, cancel) = oneshot::channel();
        let waiting = tokio::spawn(listener.wait(cancel, Duration::from_secs(10)));
        let answer = get(port, "/callback?error=access_denied&state=xyz").await;
        assert!(answer.contains("did not go through"), "{answer}");
        let url = waiting.await.unwrap().unwrap().unwrap();
        assert!(url.ends_with("error=access_denied&state=xyz"));

        let listener = LoopbackRedirect::bind().await.unwrap();
        let (cancel_tx, cancel) = oneshot::channel();
        let waiting = tokio::spawn(listener.wait(cancel, Duration::from_secs(10)));
        cancel_tx.send(()).unwrap();
        assert!(waiting.await.unwrap().unwrap().is_none());
    }
}
