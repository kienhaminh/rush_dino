use std::sync::Arc;

use uuid::Uuid;

use super::{
    context::{ModelIdentity, SpanStart, TraceContext},
    scope,
    store::TraceStore,
};

/// Opens spans for ReAct loops that run outside a chat turn's own loop.
#[derive(Clone)]
pub struct SpanOpener {
    store: Arc<TraceStore>,
    identity: ModelIdentity,
}

impl SpanOpener {
    pub fn new(store: Arc<TraceStore>, identity: ModelIdentity) -> Self {
        Self { store, identity }
    }

    pub fn with_model(&self, model: Option<&str>) -> Self {
        let mut opener = self.clone();
        if let Some(model) = model {
            opener.identity.model = model.to_owned();
        }
        opener
    }

    pub fn with_identity(&self, identity: ModelIdentity) -> Self {
        Self {
            store: self.store.clone(),
            identity,
        }
    }

    pub fn root(&self, start: SpanStart<'_>) -> Arc<TraceContext> {
        TraceContext::root(
            self.store.clone(),
            Uuid::new_v4().to_string(),
            self.identity.clone(),
            start,
        )
    }

    /// A child of the enclosing turn's span, or a new root when there is none.
    pub fn nested(&self, start: SpanStart<'_>) -> Arc<TraceContext> {
        match scope::current() {
            Some(parent) => parent.child(start),
            None => self.root(start),
        }
    }
}
