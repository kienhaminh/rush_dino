use std::sync::Arc;

use rushdino_common::Result;

use crate::{
    cron_manager::{CronJobRecord, CronTargetInput},
    tracing::{Attribution, SpanKind, SpanStart, SpanStatus, TraceContext},
};

use super::{block_reason, CronDispatch, CronTraceSource};

pub(super) fn open(
    source: CronTraceSource,
    job: &CronJobRecord,
    run_id: &str,
    trigger_kind: &str,
    session_id: Option<&str>,
) -> Arc<TraceContext> {
    let input = match &job.target {
        CronTargetInput::AgentTurn { message, .. } => Some(message.as_str()),
        CronTargetInput::WorkflowRun { .. } => None,
    };
    let nested = matches!(&source, CronTraceSource::Nested(_));
    let name = format!("cron: {}", job.name);
    let span = SpanStart {
        input_excerpt: input,
        attributes: Some(serde_json::json!({
            "cronJobId": job.id, "cronJobName": job.name,
            "cronRunId": run_id, "trigger": trigger_kind,
        })),
        attribution: Attribution {
            conversation_id: if nested {
                session_id.map(str::to_owned)
            } else {
                None
            },
            cron_job_id: Some(job.id.clone()),
            ..Default::default()
        },
        ..SpanStart::new(SpanKind::Request, &name)
    };
    match source {
        CronTraceSource::Root(opener) => opener.root(span),
        CronTraceSource::Nested(opener) => opener.nested(span),
    }
}

pub(super) fn finish(trace: &TraceContext, execution: &Result<CronDispatch>, nested: bool) {
    match execution {
        Ok(dispatch) => {
            let summary = match &dispatch.workflow_id {
                Some(workflow_id) => format!("{}: {workflow_id}", dispatch.summary),
                None => dispatch.summary.to_owned(),
            };
            trace.finish_ok(Some(if nested {
                dispatch.reply.as_deref().unwrap_or(&summary)
            } else {
                &summary
            }));
        }
        Err(error) => {
            if let Some((class, _)) = block_reason(error) {
                trace.finish(
                    SpanStatus::Error,
                    Some(class),
                    None,
                    Some(&error.to_string()),
                );
            } else {
                trace.finish_error(Some(&error.to_string()));
            }
        }
    }
}
