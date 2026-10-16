//! Workflow graph contracts, canonical command identity and Workflow budget limits.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[path = "orchestration/graph.rs"]
mod graph;

#[cfg(test)]
#[path = "orchestration/graph_tests.rs"]
mod graph_tests;

pub use graph::{
    build_workflow_node_inputs, parse_workflow_graph, ready_workflow_node_ids,
    validate_workflow_graph, validate_workflow_node_output, validate_workflow_template,
    workflow_graph_digest, workflow_graph_schema, WorkflowEdge, WorkflowEdgeMapping, WorkflowGraph,
    WorkflowGraphCapability, WorkflowGraphDiagnostic, WorkflowGraphNode, WorkflowNode,
    WorkflowScript, WorkflowValidator, MAX_WORKFLOW_GRAPH_BYTES, MAX_WORKFLOW_GRAPH_CONCURRENCY,
    MAX_WORKFLOW_GRAPH_NODES, MAX_WORKFLOW_JSON_SCHEMA_DEPTH, MAX_WORKFLOW_SCRIPT_SOURCE_BYTES,
    WORKFLOW_GRAPH_INPUT_NODE_ID,
};

/// Hash a typed, field-ordered command under an operation-specific domain.
/// Struct field order and serde materialized defaults define its identity.
pub fn command_digest<T: Serialize + ?Sized>(
    operation: &str,
    command: &T,
) -> Result<String, serde_json::Error> {
    let mut hash = Sha256::new();
    hash.update(b"rushdino:canonical:v1:");
    hash.update(operation.as_bytes());
    hash.update(b"\0");
    hash.update(serde_json::to_vec(command)?);
    Ok(hex::encode(hash.finalize()))
}

/// Resource ceilings snapshotted into each Workflow when it is admitted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PilotBudget {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub max_attempts: u32,
    #[serde(default)]
    pub max_tokens: u64,
    #[serde(default)]
    pub max_wall_time_seconds: u64,
    #[serde(default)]
    pub max_planning_attempts: u32,
    #[serde(default)]
    pub max_active_processes: u32,
    #[serde(default)]
    pub max_workflow_nodes: u32,
    #[serde(default)]
    pub max_output_bytes: u64,
    #[serde(default)]
    pub max_artifact_bytes: u64,
    pub max_cost_usd: Option<f64>,
}
