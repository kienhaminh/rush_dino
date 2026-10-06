//! Version 2 workflow graph contract.
//!
//! This module owns the immutable graph shape and its structural validation.
//! It does not own Workflow persistence, activation, node state, or scheduling.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MAX_WORKFLOW_GRAPH_BYTES: usize = 65_536;
pub const MAX_WORKFLOW_GRAPH_NODES: usize = 32;
pub const MAX_WORKFLOW_GRAPH_CONCURRENCY: u32 = 4;
pub const MAX_WORKFLOW_GRAPH_CRITERIA: usize = 128;
pub const MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE: usize = 64;
pub const MAX_WORKFLOW_GRAPH_TEXT_BYTES: usize = 8_192;
pub const MAX_WORKFLOW_GRAPH_CRITERION_BYTES: usize = 4_096;
pub const MAX_WORKFLOW_GRAPH_NODE_TIMEOUT_SECONDS: u64 = 86_400;
pub const MAX_WORKFLOW_GRAPH_NODE_ATTEMPTS: u32 = 10;
pub const MAX_WORKFLOW_GRAPH_DIAGNOSTICS: usize = 32;

/// A content-free validation finding. Paths contain schema keys and indices only.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WorkflowGraphDiagnostic {
    pub code: &'static str,
    pub path: String,
}

impl WorkflowGraphDiagnostic {
    fn new(code: &'static str, path: impl Into<String>) -> Self {
        Self {
            code,
            path: path.into(),
        }
    }
}

/// Immutable revision content for workflow graph schema version 2.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowGraph {
    pub schema_version: u32,
    pub objective: String,
    pub criteria: Vec<String>,
    pub nodes: Vec<WorkflowNode>,
    pub max_concurrency: u32,
    /// Approved Spec revisions this Workflow implements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub specs: Vec<WorkflowSpecRef>,
}

/// One approved Spec revision a Workflow is bound to; every criterion of it is
/// covered by a node or listed as out of scope for this Run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowSpecRef {
    pub slug: String,
    pub revision: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope: Vec<String>,
}

/// A node is an agent task. `agentId` is a routing hint resolved by trusted server
/// policy; it does not grant authority or select arbitrary credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowNode {
    pub id: String,
    pub capability: WorkflowGraphCapability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub instructions: String,
    pub depends_on: Vec<String>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub timeout_seconds: u64,
    pub max_attempts: u32,
    /// Spec criteria this node delivers, as `<slug>#AC-<n>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covers: Vec<String>,
}

/// The only capability admitted by schema v2. Adding capabilities requires an
/// explicit schema and executor contract change.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowGraphCapability {
    Agent,
}

/// Backward-compatible descriptive name for graph nodes.
pub type WorkflowGraphNode = WorkflowNode;

/// Parse and structurally validate a serialized v2 graph.
pub fn parse_workflow_graph(bytes: &[u8]) -> Result<WorkflowGraph, Vec<WorkflowGraphDiagnostic>> {
    if bytes.len() > MAX_WORKFLOW_GRAPH_BYTES {
        return Err(vec![WorkflowGraphDiagnostic::new(
            "graph_size_exceeded",
            "graph",
        )]);
    }
    let graph: WorkflowGraph = serde_json::from_slice(bytes)
        .map_err(|_| vec![WorkflowGraphDiagnostic::new("graph_malformed", "graph")])?;
    validate_workflow_graph(&graph)?;
    Ok(graph)
}

/// Return bounded diagnostics for shape, identifier, reference, DAG, and budget
/// violations. `Ok(())` means the graph is safe to admit as a revision.
pub fn validate_workflow_graph(graph: &WorkflowGraph) -> Result<(), Vec<WorkflowGraphDiagnostic>> {
    let mut out = Vec::new();
    if graph.schema_version != 2 {
        push(&mut out, "unsupported_graph_schema", "graph.schemaVersion");
    }
    if graph.objective.len() > MAX_WORKFLOW_GRAPH_TEXT_BYTES || graph.objective.trim().is_empty() {
        push(&mut out, "objective_invalid", "graph.objective");
    }
    if graph.criteria.len() > MAX_WORKFLOW_GRAPH_CRITERIA {
        push(&mut out, "graph_size_exceeded", "graph.criteria");
        return Err(out);
    }
    if graph.criteria.is_empty() {
        push(&mut out, "criteria_required", "graph.criteria");
    }
    let mut criteria = HashSet::new();
    for (index, criterion) in graph.criteria.iter().enumerate() {
        if !criteria.insert(criterion.trim()) {
            push(
                &mut out,
                "criterion_duplicate",
                format!("graph.criteria[{index}]"),
            );
        }
        if criterion.len() > MAX_WORKFLOW_GRAPH_CRITERION_BYTES || criterion.trim().is_empty() {
            push(
                &mut out,
                "criterion_invalid",
                format!("graph.criteria[{index}]"),
            );
        }
    }
    if graph.nodes.is_empty() {
        push(&mut out, "graph_empty", "graph.nodes");
        return Err(out);
    }
    if graph.nodes.len() > MAX_WORKFLOW_GRAPH_NODES {
        push(&mut out, "graph_size_exceeded", "graph.nodes");
        return Err(out);
    }
    if graph.max_concurrency == 0 || graph.max_concurrency > MAX_WORKFLOW_GRAPH_CONCURRENCY {
        push(
            &mut out,
            "concurrency_limit_invalid",
            "graph.maxConcurrency",
        );
    }

    if graph
        .nodes
        .iter()
        .map(|n| u64::from(n.max_attempts))
        .sum::<u64>()
        > 126
    {
        push(&mut out, "attempt_budget_exceeded", "graph.nodes");
    }
    let mut node_index = HashMap::with_capacity(graph.nodes.len());
    for (index, node) in graph.nodes.iter().enumerate() {
        let path = format!("graph.nodes[{index}]");
        if node.id.starts_with("__") {
            push(&mut out, "node_id_reserved", format!("{path}.id"));
        } else if !is_graph_id(&node.id) {
            push(&mut out, "node_id_invalid", format!("{path}.id"));
        } else if node_index.insert(node.id.as_str(), index).is_some() {
            push(&mut out, "node_id_duplicate", format!("{path}.id"));
        }
        if node
            .agent_id
            .as_deref()
            .is_some_and(|agent_id| !is_graph_id(agent_id))
        {
            push(&mut out, "agent_id_invalid", format!("{path}.agentId"));
        }
        if node.instructions.len() > MAX_WORKFLOW_GRAPH_TEXT_BYTES
            || node.instructions.trim().is_empty()
        {
            push(
                &mut out,
                "instructions_invalid",
                format!("{path}.instructions"),
            );
        }
        if node.timeout_seconds == 0
            || node.timeout_seconds > MAX_WORKFLOW_GRAPH_NODE_TIMEOUT_SECONDS
        {
            push(
                &mut out,
                "timeout_invalid",
                format!("{path}.timeoutSeconds"),
            );
        }
        if node.max_attempts == 0 || node.max_attempts > MAX_WORKFLOW_GRAPH_NODE_ATTEMPTS {
            push(
                &mut out,
                "attempt_limit_invalid",
                format!("{path}.maxAttempts"),
            );
        }
        if node.depends_on.len() > MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE
            || node.inputs.len() > MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE
            || node.outputs.len() > MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE
        {
            push(&mut out, "graph_size_exceeded", path.clone());
        }
        validate_unique_ids(
            &node.depends_on,
            "dependency_id_invalid",
            "dependency_duplicate",
            &format!("{path}.dependsOn"),
            &mut out,
        );
        validate_unique_ids(
            &node.inputs,
            "input_id_invalid",
            "input_duplicate",
            &format!("{path}.inputs"),
            &mut out,
        );
        validate_unique_ids(
            &node.outputs,
            "output_id_invalid",
            "output_duplicate",
            &format!("{path}.outputs"),
            &mut out,
        );
    }

    let mut outputs: HashMap<&str, usize> = HashMap::new();
    for (node_index, node) in graph.nodes.iter().enumerate() {
        for (output_index, output) in node.outputs.iter().enumerate() {
            if is_graph_id(output) && outputs.insert(output.as_str(), node_index).is_some() {
                push(
                    &mut out,
                    "output_id_duplicate",
                    format!("graph.nodes[{node_index}].outputs[{output_index}]"),
                );
            }
        }
    }

    let mut ancestors = vec![HashSet::new(); graph.nodes.len()];
    let mut indegree = vec![0_usize; graph.nodes.len()];
    let mut children = vec![Vec::new(); graph.nodes.len()];
    for (index, node) in graph.nodes.iter().enumerate() {
        let mut seen_dependencies = HashSet::new();
        for (dependency_index, dependency) in node.depends_on.iter().enumerate() {
            if !seen_dependencies.insert(dependency.as_str()) {
                continue;
            }
            let path = format!("graph.nodes[{index}].dependsOn[{dependency_index}]");
            match node_index.get(dependency.as_str()).copied() {
                None => push(&mut out, "dependency_missing", path),
                Some(parent) if parent == index => push(&mut out, "dependency_cycle", path),
                Some(parent) => {
                    indegree[index] += 1;
                    children[parent].push(index);
                    ancestors[index].insert(parent);
                }
            }
        }
    }

    let mut ready = VecDeque::new();
    for (index, degree) in indegree.iter().enumerate() {
        if *degree == 0 {
            ready.push_back(index);
        }
    }
    let mut topological_order = Vec::with_capacity(graph.nodes.len());
    while let Some(index) = ready.pop_front() {
        topological_order.push(index);
        for child in &children[index] {
            for ancestor in ancestors[index].clone() {
                ancestors[*child].insert(ancestor);
            }
            ancestors[*child].insert(index);
            indegree[*child] -= 1;
            if indegree[*child] == 0 {
                ready.push_back(*child);
            }
        }
    }
    if topological_order.len() != graph.nodes.len() {
        push(&mut out, "dependency_cycle", "graph.nodes");
    }

    if topological_order.len() == graph.nodes.len() {
        for (node_index, node) in graph.nodes.iter().enumerate() {
            for (input_index, input) in node.inputs.iter().enumerate() {
                let path = format!("graph.nodes[{node_index}].inputs[{input_index}]");
                match outputs.get(input.as_str()) {
                    None => push(&mut out, "input_output_missing", path),
                    Some(&producer) if !ancestors[node_index].contains(&producer) => {
                        push(&mut out, "input_not_dependency_ancestor", path)
                    }
                    Some(_) => {}
                }
            }
        }
    }

    validate_spec_refs(graph, &mut out);

    // The serialized limit applies to the admitted typed value as well as input
    // bytes, so callers that construct values directly receive the same bound.
    if serde_json::to_vec(graph).is_ok_and(|bytes| bytes.len() > MAX_WORKFLOW_GRAPH_BYTES) {
        push(&mut out, "graph_size_exceeded", "graph");
    }
    out.truncate(MAX_WORKFLOW_GRAPH_DIAGNOSTICS);
    if out.is_empty() {
        Ok(())
    } else {
        Err(out)
    }
}

/// Return ready node IDs in stable order, capped by `maxConcurrency`.
/// The caller must also exclude nodes already running or otherwise reserved.
pub fn ready_workflow_node_ids(
    graph: &WorkflowGraph,
    completed_node_ids: &HashSet<String>,
) -> Vec<String> {
    let mut ready: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            !completed_node_ids.contains(&node.id)
                && node
                    .depends_on
                    .iter()
                    .all(|dependency| completed_node_ids.contains(dependency))
        })
        .map(|node| node.id.clone())
        .collect();
    ready.sort();
    ready.truncate(graph.max_concurrency as usize);
    ready
}

/// Digest a validated typed revision using the common canonical command format.
pub fn workflow_graph_digest(graph: &WorkflowGraph) -> Result<String, serde_json::Error> {
    super::command_digest("workflow_graph_v2", graph)
}

/// JSON Schema for request/tool consumers. Runtime validation remains authoritative.
pub fn workflow_graph_schema() -> Value {
    let id = json!({
        "type": "string",
        "minLength": 1,
        "maxLength": 64,
        "pattern": "^[a-z0-9][a-z0-9_.-]*$"
    });
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "required": ["schemaVersion", "objective", "criteria", "nodes", "maxConcurrency"],
        "properties": {
            "schemaVersion": {"const": 2},
            "objective": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_TEXT_BYTES},
            "criteria": {
                "type": "array",
                "minItems": 1,
                "uniqueItems": true,
                "maxItems": MAX_WORKFLOW_GRAPH_CRITERIA,
                "items": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_CRITERION_BYTES}
            },
            "maxConcurrency": {"type": "integer", "minimum": 1, "maximum": MAX_WORKFLOW_GRAPH_CONCURRENCY},
            "specs": {
                "type": "array",
                "description": "Approved Spec revisions this Workflow implements. Every criterion of each must be covered by a node or listed in outOfScope.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["slug", "revision"],
                    "properties": {
                        "slug": id,
                        "revision": {"type": "integer", "minimum": 1},
                        "outOfScope": {"type": "array", "uniqueItems": true, "items": {"type": "string", "pattern": "^AC-[0-9]+$"}}
                    }
                }
            },
            "nodes": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_WORKFLOW_GRAPH_NODES,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "capability", "instructions", "dependsOn", "inputs", "outputs", "timeoutSeconds", "maxAttempts"],
                    "properties": {
                        "id": id,
                        "capability": {"const": "agent"},
                        "agentId": id,
                        "instructions": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_TEXT_BYTES},
                        "dependsOn": {"type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE, "uniqueItems": true, "items": id},
                        "inputs": {"type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE, "uniqueItems": true, "items": id},
                        "outputs": {"type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE, "uniqueItems": true, "items": id},
                        "timeoutSeconds": {"type": "integer", "minimum": 1, "maximum": MAX_WORKFLOW_GRAPH_NODE_TIMEOUT_SECONDS},
                        "maxAttempts": {"type": "integer", "minimum": 1, "maximum": MAX_WORKFLOW_GRAPH_NODE_ATTEMPTS},
                        "covers": {"type": "array", "uniqueItems": true, "items": {"type": "string", "pattern": "^[a-z0-9][a-z0-9_.-]*#AC-[0-9]+$"}}
                    }
                }
            }
        }
    })
}

/// Spec refs are unique by slug, and every covered or out-of-scope criterion
/// names a bound Spec and an `AC-<n>` id. Coverage against the approved
/// revision is checked at admission, where the Spec store is available.
fn validate_spec_refs(graph: &WorkflowGraph, out: &mut Vec<WorkflowGraphDiagnostic>) {
    let mut slugs = HashSet::new();
    for (index, spec) in graph.specs.iter().enumerate() {
        let path = format!("graph.specs[{index}]");
        if !is_graph_id(&spec.slug) || spec.revision == 0 {
            push(out, "spec_ref_invalid", path.clone());
        } else if !slugs.insert(spec.slug.as_str()) {
            push(out, "spec_ref_duplicate", path.clone());
        }
        for (ac, id) in spec.out_of_scope.iter().enumerate() {
            if !is_criterion_id(id) {
                push(
                    out,
                    "spec_criterion_invalid",
                    format!("{path}.outOfScope[{ac}]"),
                );
            }
        }
    }
    for (index, node) in graph.nodes.iter().enumerate() {
        for (cover, reference) in node.covers.iter().enumerate() {
            let valid = reference
                .split_once('#')
                .is_some_and(|(slug, id)| slugs.contains(slug) && is_criterion_id(id));
            if !valid {
                push(
                    out,
                    "spec_cover_invalid",
                    format!("graph.nodes[{index}].covers[{cover}]"),
                );
            }
        }
    }
}

fn is_criterion_id(value: &str) -> bool {
    value
        .strip_prefix("AC-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn validate_unique_ids(
    ids: &[String],
    invalid_code: &'static str,
    duplicate_code: &'static str,
    path: &str,
    out: &mut Vec<WorkflowGraphDiagnostic>,
) {
    if ids.len() > MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE {
        return;
    }
    let mut seen = HashSet::new();
    for (index, id) in ids.iter().enumerate() {
        if !is_graph_id(id) {
            push(out, invalid_code, format!("{path}[{index}]"));
        } else if !seen.insert(id.as_str()) {
            push(out, duplicate_code, format!("{path}[{index}]"));
        }
    }
}

fn is_graph_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 64 {
        return false;
    }
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(byte) if byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-' | b'.')
        })
}

fn push(out: &mut Vec<WorkflowGraphDiagnostic>, code: &'static str, path: impl Into<String>) {
    if out.len() < MAX_WORKFLOW_GRAPH_DIAGNOSTICS {
        out.push(WorkflowGraphDiagnostic::new(code, path));
    }
}
