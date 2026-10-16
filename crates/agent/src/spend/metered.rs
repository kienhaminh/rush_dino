use std::sync::{atomic::Ordering, Arc};

use rushdino_common::Result;
use rushdino_providers::{
    types::{ChatChunk, ChatRequest, ChatResponse, Usage},
    Provider, ProviderService,
};
use tokio::sync::mpsc;

use super::{budget_exceeded, Decision, Origin, Settlement, SpendLedger, SpendRequest};
use crate::safety::KillSwitch;

const DEFAULT_COMPLETION_ESTIMATE: u64 = 4_096;

struct Reservation {
    ledger: Arc<SpendLedger>,
    id: String,
    kill: Option<Arc<KillSwitch>>,
    settled: bool,
}

impl Reservation {
    async fn settle(mut self, settlement: Settlement) {
        self.settled = true;
        if let Err(error) = self.ledger.settle(&self.id, settlement).await {
            tracing::warn!(reservation_id = %self.id, %error, "spend settlement failed");
        }
    }
}

/// A call dropped mid-flight, e.g. by a stopped Trial, may still be billed.
impl Drop for Reservation {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (ledger, id) = (self.ledger.clone(), std::mem::take(&mut self.id));
        runtime.spawn(async move {
            if let Err(error) = ledger.settle(&id, Settlement::Unknown).await {
                tracing::warn!(reservation_id = %id, %error, "spend settlement failed");
            }
        });
    }
}

pub fn provider_label(provider: &Provider) -> &'static str {
    match provider {
        ProviderService::Ollama(_) => "ollama",
        ProviderService::OpenAI(_) => "openai",
        ProviderService::OpenRouter(_) => "openrouter",
        ProviderService::Anthropic(_) => "anthropic",
        ProviderService::OpenCode(_) => "opencode",
    }
}

/// Global-cap decision for work about to run on `provider`, before it reserves.
pub async fn precheck(
    ledger: &SpendLedger,
    origin: Origin,
    provider: &Provider,
) -> Result<Decision> {
    precheck_with_model(ledger, origin, provider, provider.model()).await
}

pub(crate) async fn precheck_with_model(
    ledger: &SpendLedger,
    origin: Origin,
    provider: &Provider,
    model: &str,
) -> Result<Decision> {
    let metering = ledger.metering(
        provider_label(provider),
        model,
        provider.subscription_auth(),
    );
    ledger.check(origin, metering).await
}

async fn admit(provider: &Provider, request: &ChatRequest) -> Result<Option<Reservation>> {
    let Some(scope) = super::current() else {
        tracing::warn!(model = provider.model(), "LLM call outside a spend scope");
        return Ok(None);
    };
    let kill = (scope.origin != Origin::Interactive).then(|| scope.ledger.kill_switch().clone());
    if kill.as_ref().is_some_and(|kill| kill.engaged()) {
        return Err(crate::safety::halted());
    }
    let prompt_tokens = request
        .messages
        .iter()
        .map(|message| rushdino_providers::estimate_tokens(&message.content) as u64)
        .sum();
    let spend = SpendRequest {
        reservation_id: uuid::Uuid::new_v4().to_string(),
        origin: scope.origin,
        source_id: scope.source_id.clone(),
        provider: provider_label(provider).to_owned(),
        model: request
            .model
            .clone()
            .unwrap_or_else(|| provider.model().to_owned()),
        subscription: provider.subscription_auth(),
        prompt_tokens,
        completion_tokens: request
            .max_tokens
            .map_or(DEFAULT_COMPLETION_ESTIMATE, u64::from),
    };
    match scope.ledger.reserve(&spend).await? {
        Decision::Deny => {
            record_cap_hit(&scope.ledger, &spend, Decision::Deny).await;
            Err(budget_exceeded())
        }
        decision => {
            if decision == Decision::Warn && !scope.warned.swap(true, Ordering::Relaxed) {
                record_cap_hit(&scope.ledger, &spend, decision).await;
            }
            Ok(Some(Reservation {
                ledger: scope.ledger,
                id: spend.reservation_id,
                kill,
                settled: false,
            }))
        }
    }
}

async fn record_cap_hit(ledger: &SpendLedger, spend: &SpendRequest, decision: Decision) {
    let parent =
        crate::tracing::scope::current().map(|span| (span.trace_id.clone(), span.span_id.clone()));
    let source = spend.source_id.clone();
    let attribution = match spend.origin {
        Origin::Cron => crate::tracing::Attribution {
            cron_job_id: source,
            ..Default::default()
        },
        Origin::WorkflowNode => crate::tracing::Attribution {
            workflow_id: source,
            ..Default::default()
        },
        Origin::LearningReview => crate::tracing::Attribution {
            project_id: source,
            ..Default::default()
        },
        Origin::Inbox | Origin::Task => Default::default(),
        _ => crate::tracing::Attribution {
            conversation_id: source,
            ..Default::default()
        },
    };
    crate::tracing::control::record_logged(
        ledger.pool(),
        crate::tracing::control::ControlSpan {
            name: "spend_cap_reached",
            reason: super::BUDGET_EXCEEDED,
            parent,
            attribution,
            attributes: serde_json::json!({
                "decision": if decision == Decision::Deny { "deny" } else { "warn" },
                "origin": spend.origin.as_str(),
                "sourceId": spend.source_id,
                "provider": spend.provider,
                "model": spend.model,
            }),
        },
    )
    .await;
}

/// A call that failed before producing output costs nothing.
fn failure_settlement(error: &rushdino_common::AppError) -> Settlement {
    match error {
        rushdino_common::AppError::ProviderFailed(failure) if failure.kind.is_definite() => {
            Settlement::Finished {
                usage: Some((0, 0)),
            }
        }
        _ => Settlement::Unknown,
    }
}

fn usage_of(usage: Option<&Usage>) -> Option<(u64, u64)> {
    usage.map(|u| (u64::from(u.prompt_tokens), u64::from(u.completion_tokens)))
}

pub async fn chat(provider: &Provider, request: ChatRequest) -> Result<ChatResponse> {
    let reservation = admit(provider, &request).await?;
    let result = match reservation.as_ref().and_then(|r| r.kill.clone()) {
        Some(kill) => kill.guard(provider.chat(request)).await,
        None => provider.chat(request).await,
    };
    if let Some(reservation) = reservation {
        reservation
            .settle(match &result {
                Ok(response) => Settlement::Finished {
                    usage: usage_of(response.usage.as_ref()),
                },
                Err(error) => failure_settlement(error),
            })
            .await;
    }
    result
}

/// Runs a provider call whose spend is already covered by an enclosing
/// reservation, such as a Workflow node's aggregate token reservation.
///
/// The call still observes the current non-interactive kill switch, but does
/// not create or settle a per-call ledger reservation.
pub(crate) async fn pre_reserved_chat(
    provider: &Provider,
    request: ChatRequest,
) -> Result<ChatResponse> {
    let kill = super::current().and_then(|scope| {
        (scope.origin != Origin::Interactive).then(|| scope.ledger.kill_switch().clone())
    });
    match kill {
        Some(kill) => {
            if kill.engaged() {
                return Err(crate::safety::halted());
            }
            kill.guard(provider.chat(request)).await
        }
        None => provider.chat(request).await,
    }
}

/// Settles before forwarding the final chunk, so the caller never observes a
/// finished stream whose spend is still held.
pub async fn stream_chat(
    provider: &Provider,
    request: ChatRequest,
) -> Result<mpsc::Receiver<ChatChunk>> {
    let reservation = admit(provider, &request).await?;
    let mut upstream = match provider.stream_chat(request).await {
        Ok(upstream) => upstream,
        Err(error) => {
            if let Some(reservation) = reservation {
                reservation.settle(failure_settlement(&error)).await;
            }
            return Err(error);
        }
    };
    let Some(reservation) = reservation else {
        return Ok(upstream);
    };
    let (tx, rx) = mpsc::channel(64);
    let killed = reservation.kill.as_ref().map(|kill| kill.until_engaged());
    tokio::spawn(async move {
        let mut reservation = Some(reservation);
        let mut usage = None;
        let killed = async move {
            match killed {
                Some(killed) => killed.await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(killed);
        loop {
            let chunk = tokio::select! {
                biased;
                () = &mut killed => break,
                () = tx.closed() => break,
                chunk = upstream.recv() => chunk,
            };
            let Some(chunk) = chunk else { break };
            usage = usage_of(chunk.usage.as_ref()).or(usage);
            if chunk.done {
                if let Some(reservation) = reservation.take() {
                    let settlement = match &chunk.error {
                        Some(failure) if failure.kind.is_definite() => Settlement::Finished {
                            usage: Some((0, 0)),
                        },
                        _ => Settlement::Finished { usage },
                    };
                    reservation.settle(settlement).await;
                }
            }
            if tx.send(chunk).await.is_err() {
                break;
            }
        }
        if let Some(reservation) = reservation {
            reservation.settle(Settlement::Unknown).await;
        }
    });
    Ok(rx)
}
