use std::sync::Arc;

use rushdino_common::Result;

use crate::{
    cron_manager::{CronJobRecord, CronTargetInput},
    tracing::{Attribution, SpanKind, SpanOpener, SpanStart, SpanStatus, TraceContext},
};

use super::{block_reason, CronDispatch};

pub(super) fn open(
    opener: SpanOpener,
    job: &CronJobRecord,
    run_id: &str,
    trigger_kind: &str,
) -> Arc<TraceContext> {
    let input = match &job.target {
        CronTargetInput::AgentTurn { message, .. } => Some(message.as_str()),
        CronTargetInput::WorkflowRun { .. } | CronTargetInput::Task { .. } => None,
    };
    let name = format!("cron: {}", job.name);
    let span = SpanStart {
        input_excerpt: input,
        attributes: Some(serde_json::json!({
            "cronJobId": job.id, "cronJobName": job.name,
            "cronRunId": run_id, "trigger": trigger_kind,
        })),
        attribution: Attribution {
            cron_job_id: Some(job.id.clone()),
            ..Default::default()
        },
        ..SpanStart::new(SpanKind::Request, &name)
    };
    opener.root(span)
}

pub(super) fn finish(trace: &TraceContext, execution: &Result<CronDispatch>) {
    match execution {
        Ok(dispatch) => {
            let summary = match &dispatch.workflow_id {
                Some(workflow_id) => format!("{}: {workflow_id}", dispatch.summary),
                None => dispatch.summary.to_owned(),
            };
            trace.finish_ok(Some(&summary));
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
