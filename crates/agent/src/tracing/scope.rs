use std::{future::Future, sync::Arc};

use super::context::TraceContext;

tokio::task_local! {
    static CURRENT: Arc<TraceContext>;
}

/// Makes `trace` the parent for spans opened by tools running inside `future`.
pub async fn within<F: Future>(trace: Option<&Arc<TraceContext>>, future: F) -> F::Output {
    match trace {
        Some(trace) => CURRENT.scope(trace.clone(), future).await,
        None => future.await,
    }
}

pub fn current() -> Option<Arc<TraceContext>> {
    CURRENT.try_with(Clone::clone).ok()
}
