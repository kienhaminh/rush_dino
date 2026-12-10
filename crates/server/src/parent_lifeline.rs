//! The desktop app's lifeline: a foreground server it launched shuts down once the
//! desktop's end of stdin closes, however the desktop ended (quit, signal, kill or crash).

use std::io::Read as _;
use std::sync::OnceLock;

use tokio::sync::watch;

/// Set by the desktop app on the server it launches; never set otherwise.
pub const PARENT_LIFELINE_ENV: &str = "RUSHDINO_PARENT_LIFELINE";

static CLOSED: OnceLock<watch::Receiver<bool>> = OnceLock::new();

/// Treats stdin as the parent's lifeline from now on. A detached thread reads it to EOF,
/// so the blocking read never holds up the runtime's own shutdown.
pub fn watch_stdin() {
    rushdino_common::server_lifetime::mark_desktop_bound();
    CLOSED.get_or_init(|| {
        let (closed, receiver) = watch::channel(false);
        let _ = std::thread::Builder::new()
            .name("parent-lifeline".to_owned())
            .spawn(move || {
                let mut stdin = std::io::stdin();
                let mut chunk = [0u8; 256];
                loop {
                    match stdin.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                tracing::info!("parent lifeline closed; shutting down");
                let _ = closed.send(true);
            });
        receiver
    });
}

/// Resolves once a watched lifeline closes; never when none is watched.
pub(crate) async fn closed() {
    let Some(receiver) = CLOSED.get() else {
        return std::future::pending().await;
    };
    let _ = receiver.clone().wait_for(|closed| *closed).await;
}
