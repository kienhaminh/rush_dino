#[path = "orchestration/cancel.rs"]
mod cancel;
#[path = "orchestration/coder.rs"]
mod coder;
#[path = "orchestration/graph.rs"]
mod graph;
#[path = "orchestration/plan.rs"]
mod plan;
#[path = "orchestration/plan_validation.rs"]
mod plan_validation;
#[path = "orchestration/probe.rs"]
mod probe;
#[path = "orchestration/reconcile.rs"]
mod reconcile;
#[path = "orchestration/types.rs"]
mod types;
#[path = "orchestration/validation/mod.rs"]
mod validation;

#[cfg(test)]
#[path = "orchestration/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "orchestration/plan_tests.rs"]
mod plan_tests;

#[cfg(test)]
#[path = "orchestration/graph_tests.rs"]
mod graph_tests;

pub use cancel::{command_operation, parse_cancel, CancelCommand, CancelOperation, CancelPayload};
pub use coder::{parse_coder_reply, CoderOutcomeKind, CoderReply};
pub use graph::{
    parse_workflow_graph, ready_workflow_node_ids, validate_workflow_graph, workflow_graph_digest,
    workflow_graph_schema, WorkflowGraph, WorkflowGraphCapability, WorkflowGraphDiagnostic,
    WorkflowGraphNode, WorkflowNode, MAX_WORKFLOW_GRAPH_BYTES, MAX_WORKFLOW_GRAPH_CONCURRENCY,
    MAX_WORKFLOW_GRAPH_NODES,
};
pub use plan::{
    parse_plan, parse_planner_reply, plan_digest, CompletionPolicy, PlanDiagnostic, PlanEffort,
    PlanLimits, PlanNode, PlanRole, PlanV1, PlannerReply, TaskRequirements, MAX_PLAN_DIAGNOSTICS,
};
pub use plan_validation::{validate_plan, PlanContext, FIXTURE_MODEL};
pub use probe::{
    command_digest, parse_probe, parse_probe_reply, parse_resume, FixtureModel, ProbeCapability,
    ProbeCommand, ProbeOutcome, ProbeReply, ResumeCommand, ResumeOperation, ResumePayload,
};
pub use reconcile::{parse_reconcile, ReconcileCommand, ReconcileOperation, ReconcilePayload};
pub use types::*;

#[path = "orchestration/work.rs"]
mod work;
pub use work::{canonical_digest, parse_create_work, CreateWorkCommand};
