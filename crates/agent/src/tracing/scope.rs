use std::{future::Future, sync::Arc};

use futures::future::Either;

use super::context::TraceContext;

tokio::task_local! {
    static CURRENT: Arc<TraceContext>;
}

/// Makes `trace` the parent for spans opened by tools running inside `future`.
pub fn within<F: Future>(
    trace: Option<&Arc<TraceContext>>,
    future: F,
) -> impl Future<Output = F::Output> {
    match trace {
        Some(trace) => Either::Left(CURRENT.scope(trace.clone(), future)),
        None => Either::Right(future),
    }
}

pub fn current() -> Option<Arc<TraceContext>> {
    CURRENT.try_with(Clone::clone).ok()
}

/// Attribute an outbound action only when this trace belongs to the executing bot.
pub async fn record_bot_service(bot: &str, service_key: &str) {
    if let Some(trace) = current() {
        if trace.bot_account().is_some_and(|(actor, _)| actor == bot) {
            trace.record_bot_service(service_key).await;
        }
    }
}
