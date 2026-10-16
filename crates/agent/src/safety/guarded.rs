//! Kill-switch scope for provider calls. Calls made under an enforcing scope
//! are refused while the switch is engaged and dropped when it engages
//! mid-flight; operator-present work keeps answering. Scoped futures are
//! boxed: they wrap whole engine turns, which would overflow test stacks.
use std::{future::Future, sync::Arc};

use rushdino_common::Result;
use rushdino_providers::{
    types::{ChatChunk, ChatRequest, ChatResponse},
    Provider,
};
use tokio::sync::mpsc;

use super::KillSwitch;

#[derive(Clone)]
struct Scope {
    kill: Arc<KillSwitch>,
    enforced: bool,
}

tokio::task_local! {
    static SCOPE: Scope;
}

/// Runs autonomous work whose provider calls the kill switch stops.
pub async fn killable<F: Future>(kill: Arc<KillSwitch>, future: F) -> F::Output {
    SCOPE
        .scope(
            Scope {
                kill,
                enforced: true,
            },
            Box::pin(future),
        )
        .await
}

/// Runs operator-present work, which keeps answering while the switch is engaged.
pub async fn interactive<F: Future>(kill: Arc<KillSwitch>, future: F) -> F::Output {
    SCOPE
        .scope(
            Scope {
                kill,
                enforced: false,
            },
            Box::pin(future),
        )
        .await
}

/// Keeps an enclosing scope; otherwise runs `future` as killable.
pub async fn ensure_killable<F: Future>(kill: &Arc<KillSwitch>, future: F) -> F::Output {
    match SCOPE.try_with(Clone::clone).ok() {
        Some(scope) => SCOPE.scope(scope, Box::pin(future)).await,
        None => killable(kill.clone(), future).await,
    }
}

/// Makes nested autonomous work (delegations, tool-driven turns) killable,
/// even under an operator-present scope.
pub async fn nested_killable<F: Future>(future: F) -> F::Output {
    match SCOPE.try_with(Clone::clone).ok() {
        Some(scope) => killable(scope.kill, future).await,
        None => Box::pin(future).await,
    }
}

fn enforced() -> Option<Arc<KillSwitch>> {
    SCOPE
        .try_with(|scope| scope.enforced.then(|| scope.kill.clone()))
        .ok()
        .flatten()
}

/// One provider call, stopped by the kill switch under an enforcing scope.
pub async fn chat(provider: &Provider, request: ChatRequest) -> Result<ChatResponse> {
    match enforced() {
        Some(kill) => kill.guard(provider.chat(request)).await,
        None => provider.chat(request).await,
    }
}

/// A streamed provider call; under an enforcing scope the stream ends when the
/// switch engages.
pub async fn stream_chat(
    provider: &Provider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let Some(kill) = enforced() else {
        return provider.stream_chat(request).await;
    };
    if kill.engaged() {
        return Err(super::halted());
    }
    let mut upstream = provider.stream_chat(request).await?;
    let (tx, rx) = mpsc::channel(64);
    let killed = kill.until_engaged();
    tokio::spawn(async move {
        tokio::pin!(killed);
        loop {
            let chunk = tokio::select! {
                biased;
                () = &mut killed => break,
                () = tx.closed() => break,
                chunk = upstream.recv() => chunk,
            };
            let Some(chunk) = chunk else { break };
            if tx.send(chunk).await.is_err() {
                break;
            }
        }
    });
    Ok(rx)
}
