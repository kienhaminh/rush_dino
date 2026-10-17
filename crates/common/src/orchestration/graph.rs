//! Versioned workflow graph contracts.
//!
//! This module owns the immutable graph shape and its structural validation.
//! It does not own Workflow persistence, activation, node state, or scheduling.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::de::Error as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MAX_WORKFLOW_GRAPH_BYTES: usize = 65_536;
pub const MAX_WORKFLOW_GRAPH_NODES: usize = 32;
pub const MAX_WORKFLOW_GRAPH_CONCURRENCY: u32 = 4;
pub const MAX_WORKFLOW_GRAPH_CRITERIA: usize = 128;
pub const MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE: usize = 64;
pub const MAX_WORKFLOW_GRAPH_TEXT_BYTES: usize = 8_192;
pub const MAX_WORKFLOW_SCRIPT_SOURCE_BYTES: usize = 65_536;
pub const MAX_WORKFLOW_GRAPH_CRITERION_BYTES: usize = 4_096;
pub const MAX_WORKFLOW_GRAPH_NODE_TIMEOUT_SECONDS: u64 = 86_400;
pub const MAX_WORKFLOW_GRAPH_NODE_ATTEMPTS: u32 = 10;
pub const MAX_WORKFLOW_GRAPH_DIAGNOSTICS: usize = 32;
pub const MAX_WORKFLOW_JSON_SCHEMA_DEPTH: usize = 32;
pub const WORKFLOW_GRAPH_INPUT_NODE_ID: &str = "__input";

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

    /// Repair guidance for codes whose fix is not evident from the code alone.
    fn hint(&self) -> Option<&'static str> {
        match self.code {
            "legacy_io_requires_v2" => Some(
                "schemaVersion 3 and 4 nodes keep `inputs: []` and `outputs: []`; pass data through `edges` mappings and declare `inputSchema`/`outputSchema`",
            ),
            "capability_requires_v3" => Some(
                "schemaVersion 2 nodes support only `agent`; use schemaVersion 3 for `function` and `agent_session`",
            ),
            "node_input_schema_required" | "node_output_schema_required" => Some(
                "schemaVersion 3 nodes declare object `inputSchema` and `outputSchema`",
            ),
            _ => None,
        }
    }
}

impl std::fmt::Display for WorkflowGraphDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {}", self.code, self.path)?;
        if let Some(hint) = self.hint() {
            write!(f, " ({hint})")?;
        }
        Ok(())
    }
}

/// Immutable revision content for workflow graph schema versions 2, 3 and 4.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowGraph {
    pub schema_version: u32,
    pub objective: String,
    pub criteria: Vec<String>,
    pub nodes: Vec<WorkflowNode>,
    pub max_concurrency: u32,
    /// Approved Spec revisions this Workflow implements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub specs: Vec<WorkflowSpecRef>,
    /// Static template input used by version 3 graph edges from `__input`.
    #[serde(default = "empty_object", skip_serializing_if = "is_empty_object")]
    pub input: Value,
    /// Schema for the graph's static input value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
    /// Version 4 validator for the integrated workflow output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator: Option<WorkflowValidator>,
    /// Explicit JSON Pointer mappings for version 3 graphs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<WorkflowEdge>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkflowGraphRepr {
    schema_version: u32,
    objective: String,
    criteria: Vec<String>,
    nodes: Vec<WorkflowNode>,
    max_concurrency: u32,
    #[serde(default)]
    specs: Vec<WorkflowSpecRef>,
    #[serde(default = "empty_object")]
    input: Value,
    #[serde(default)]
    input_schema: Option<Value>,
    #[serde(default)]
    validator: Option<WorkflowValidator>,
    #[serde(default)]
    edges: Vec<WorkflowEdge>,
}

impl<'de> Deserialize<'de> for WorkflowGraph {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        if graph_has_v4_fields(&value) {
            return Err(D::Error::custom(
                "version 4 graph fields require schemaVersion 4",
            ));
        }
        let raw = serde_json::from_value::<WorkflowGraphRepr>(value).map_err(D::Error::custom)?;
        Ok(Self {
            schema_version: raw.schema_version,
            objective: raw.objective,
            criteria: raw.criteria,
            nodes: raw.nodes,
            max_concurrency: raw.max_concurrency,
            specs: raw.specs,
            input: raw.input,
            input_schema: raw.input_schema,
            validator: raw.validator,
            edges: raw.edges,
        })
    }
}

fn graph_has_v4_fields(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if !matches!(
        object.get("schemaVersion").and_then(Value::as_u64),
        Some(2 | 3)
    ) {
        return false;
    }
    object.contains_key("validator")
        || object
            .get("nodes")
            .and_then(Value::as_array)
            .is_some_and(|nodes| {
                nodes.iter().any(|node| {
                    node.as_object().is_some_and(|node| {
                        node.contains_key("script") || node.contains_key("validator")
                    })
                })
            })
}

fn graph_has_v4_incompatible_node_fields(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if object.get("schemaVersion").and_then(Value::as_u64) != Some(4) {
        return false;
    }
    object
        .get("nodes")
        .and_then(Value::as_array)
        .is_some_and(|nodes| {
            nodes.iter().any(|node| {
                node.as_object().is_some_and(|node| {
                    node.contains_key("agentId") || node.contains_key("function")
                })
            })
        })
}

/// Pinned source for one schema version 4 workflow script.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowScript {
    pub source: String,
}

/// Pinned validator source and the criteria it must assess.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowValidator {
    pub source: String,
    pub criteria: Vec<String>,
}

/// A data-flow edge between nodes, or from the graph's `__input` value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub mappings: Vec<WorkflowEdgeMapping>,
}

/// Copies one value from a producer JSON Pointer to a consumer JSON Pointer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowEdgeMapping {
    pub from_pointer: String,
    pub to_pointer: String,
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

/// A node is an agent task, bounded function call, session task, or pinned script.
/// `agentId` is a routing hint resolved by trusted server policy; it does not
/// grant authority or select arbitrary credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowNode {
    pub id: String,
    pub capability: WorkflowGraphCapability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub instructions: String,
    pub depends_on: Vec<String>,
    /// Version 2 data references; always empty, and so optional, in versions 3 and 4.
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
    pub timeout_seconds: u64,
    pub max_attempts: u32,
    /// Spec criteria this node delivers, as `<slug>#AC-<n>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covers: Vec<String>,
    /// Trusted registry key used only by a version 3 function node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    /// Pinned source for a version 4 script node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<WorkflowScript>,
    /// Node-level validation policy for a version 4 script node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator: Option<WorkflowValidator>,
    /// JSON Schema applied to this node's assembled JSON input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
    /// JSON Schema applied to this node's JSON output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Static function arguments or initial session input, merged before edge mappings.
    #[serde(default = "empty_object", skip_serializing_if = "is_empty_object")]
    pub arguments: Value,
}

/// Capabilities admitted by workflow graph schemas 3 and 4. Version 2 remains
/// restricted to `Agent`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowGraphCapability {
    Agent,
    Function,
    AgentSession,
    Script,
}

/// Backward-compatible descriptive name for graph nodes.
pub type WorkflowGraphNode = WorkflowNode;

/// Parse and structurally validate a serialized version 2, 3 or 4 graph.
pub fn parse_workflow_graph(bytes: &[u8]) -> Result<WorkflowGraph, Vec<WorkflowGraphDiagnostic>> {
    if bytes.len() > MAX_WORKFLOW_GRAPH_BYTES {
        return Err(vec![WorkflowGraphDiagnostic::new(
            "graph_size_exceeded",
            "graph",
        )]);
    }
    let value = serde_json::from_slice::<Value>(bytes)
        .map_err(|_| vec![WorkflowGraphDiagnostic::new("graph_malformed", "graph")])?;
    if graph_has_v4_fields(&value) {
        return Err(vec![WorkflowGraphDiagnostic::new(
            "graph_feature_requires_v4",
            "graph.schemaVersion",
        )]);
    }
    if graph_has_v4_incompatible_node_fields(&value) {
        return Err(vec![WorkflowGraphDiagnostic::new(
            "node_field_incompatible",
            "graph.nodes",
        )]);
    }
    let graph: WorkflowGraph = serde_json::from_value(value)
        .map_err(|_| vec![WorkflowGraphDiagnostic::new("graph_malformed", "graph")])?;
    validate_workflow_graph(&graph)?;
    Ok(graph)
}

/// Return bounded diagnostics for shape, identifier, reference, DAG, and budget
/// violations. `Ok(())` means the graph is safe to admit as a revision.
pub fn validate_workflow_graph(graph: &WorkflowGraph) -> Result<(), Vec<WorkflowGraphDiagnostic>> {
    validate_workflow_graph_inner(graph, true)
}

/// Validate a saved graph template before its required runtime input exists.
/// The declared graph input schema and all mappings are still checked.
pub fn validate_workflow_template(
    graph: &WorkflowGraph,
) -> Result<(), Vec<WorkflowGraphDiagnostic>> {
    validate_workflow_graph_inner(graph, false)
}

fn validate_workflow_graph_inner(
    graph: &WorkflowGraph,
    validate_input_value: bool,
) -> Result<(), Vec<WorkflowGraphDiagnostic>> {
    let mut out = Vec::new();
    if !matches!(graph.schema_version, 2..=4) {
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

    match graph.schema_version {
        2 | 3 if graph.validator.is_some() => {
            push(&mut out, "graph_feature_requires_v4", "graph.validator");
        }
        4 => match &graph.validator {
            Some(validator) => {
                validate_validator(validator, "graph.validator", &mut out);
                if validator.criteria != graph.criteria {
                    push(
                        &mut out,
                        "workflow_validator_criteria_mismatch",
                        "graph.validator.criteria",
                    );
                }
            }
            None => push(&mut out, "workflow_validator_required", "graph.validator"),
        },
        _ => {}
    }

    if graph.schema_version == 2 {
        if !graph.edges.is_empty() || graph.input_schema.is_some() || !is_empty_object(&graph.input)
        {
            push(&mut out, "graph_feature_requires_v3", "graph.schemaVersion");
        }
    } else if matches!(graph.schema_version, 3 | 4) {
        match &graph.input_schema {
            Some(schema) => {
                validate_json_schema(schema, "graph.inputSchema", &mut out);
                if validate_input_value {
                    validate_json_instance(schema, &graph.input, "graph.input", 0, &mut out);
                }
            }
            None if !is_empty_object(&graph.input)
                || graph
                    .edges
                    .iter()
                    .any(|edge| edge.from == WORKFLOW_GRAPH_INPUT_NODE_ID) =>
            {
                push(&mut out, "graph_input_schema_required", "graph.inputSchema");
            }
            None => {}
        }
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
        if graph.schema_version != 4 && (node.script.is_some() || node.validator.is_some()) {
            push(&mut out, "graph_feature_requires_v4", path.clone());
        }
        match graph.schema_version {
            2 if node.capability == WorkflowGraphCapability::Script => {
                push(
                    &mut out,
                    "capability_requires_v4",
                    format!("{path}.capability"),
                );
            }
            2 if node.capability != WorkflowGraphCapability::Agent => {
                push(
                    &mut out,
                    "capability_requires_v3",
                    format!("{path}.capability"),
                );
            }
            3 => validate_v3_node(node, &path, &mut out),
            4 => validate_v4_node(node, &path, &mut out),
            _ => {}
        }
        if graph.schema_version == 2
            && (node.function.is_some()
                || node.input_schema.is_some()
                || node.output_schema.is_some()
                || !is_empty_object(&node.arguments))
        {
            push(&mut out, "node_feature_requires_v3", path.clone());
        }
        if node.instructions.len() > MAX_WORKFLOW_GRAPH_TEXT_BYTES
            || (!matches!(
                node.capability,
                WorkflowGraphCapability::Function | WorkflowGraphCapability::Script
            ) && node.instructions.trim().is_empty())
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
    if graph.schema_version == 2 {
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

    if graph.schema_version == 2 && topological_order.len() == graph.nodes.len() {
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

    if matches!(graph.schema_version, 3 | 4) {
        validate_graph_edges(graph, &node_index, &mut out);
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

/// Assemble one node's inputs. Version 2 preserves the legacy named-output
/// envelope; versions 3 and 4 start with `arguments`, apply incoming pointer
/// maps, then validate the result against the node's input schema.
pub fn build_workflow_node_inputs(
    graph: &WorkflowGraph,
    node: &WorkflowNode,
    successes: &HashMap<String, String>,
) -> Result<Value, Vec<WorkflowGraphDiagnostic>> {
    let mut diagnostics = Vec::new();
    if graph.schema_version == 2 {
        let mut outputs = serde_json::Map::new();
        for input in &node.inputs {
            let Some(producer) = graph
                .nodes
                .iter()
                .find(|producer| producer.outputs.contains(input))
            else {
                push(
                    &mut diagnostics,
                    "input_output_missing",
                    "graph.nodes.inputs",
                );
                continue;
            };
            let Some(value) = successes.get(&producer.id) else {
                push(
                    &mut diagnostics,
                    "input_value_missing",
                    "graph.nodes.inputs",
                );
                continue;
            };
            outputs.insert(input.clone(), Value::String(value.clone()));
        }
        if diagnostics.is_empty() {
            return Ok(json!({"outputs": outputs}));
        }
        return Err(diagnostics);
    }

    if !matches!(graph.schema_version, 3 | 4) {
        push(
            &mut diagnostics,
            "unsupported_graph_schema",
            "graph.schemaVersion",
        );
        return Err(diagnostics);
    }
    let Some(input_schema) = &node.input_schema else {
        push(
            &mut diagnostics,
            "node_input_schema_required",
            "graph.nodes.inputSchema",
        );
        return Err(diagnostics);
    };
    let mut assembled = node.arguments.clone();
    let mut source_values = Vec::new();
    let mut mappings: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.to == node.id)
        .flat_map(|edge| {
            edge.mappings
                .iter()
                .map(move |mapping| (edge.from.as_str(), mapping))
        })
        .collect();
    mappings.sort_by(|(source_a, a), (source_b, b)| {
        (&a.to_pointer, source_a, &a.from_pointer).cmp(&(&b.to_pointer, source_b, &b.from_pointer))
    });
    for (source, mapping) in mappings {
        let source_value = if source == WORKFLOW_GRAPH_INPUT_NODE_ID {
            match &graph.input_schema {
                Some(schema) => {
                    validate_json_schema(schema, "graph.inputSchema", &mut diagnostics);
                    validate_json_instance(
                        schema,
                        &graph.input,
                        "graph.input",
                        0,
                        &mut diagnostics,
                    );
                    &graph.input
                }
                None => {
                    push(
                        &mut diagnostics,
                        "graph_input_schema_required",
                        "graph.inputSchema",
                    );
                    continue;
                }
            }
        } else {
            let Some(producer) = graph.nodes.iter().find(|producer| producer.id == source) else {
                push(&mut diagnostics, "edge_source_missing", "graph.edges");
                continue;
            };
            let Some(raw) = successes.get(source) else {
                push(&mut diagnostics, "input_value_missing", "graph.edges");
                continue;
            };
            match validate_workflow_node_output(producer, raw) {
                Ok(value) => {
                    // Kept alive in `source_values` until all mapping reads finish.
                    source_values.push(value);
                    source_values.last().expect("just pushed")
                }
                Err(mut errors) => {
                    diagnostics.append(&mut errors);
                    continue;
                }
            }
        };
        let Some(value) = resolve_json_pointer(source_value, &mapping.from_pointer) else {
            push(
                &mut diagnostics,
                "mapping_source_missing",
                "graph.edges.mappings",
            );
            continue;
        };
        if set_json_pointer(&mut assembled, &mapping.to_pointer, value.clone()).is_err() {
            push(
                &mut diagnostics,
                "mapping_target_invalid",
                "graph.nodes.arguments",
            );
        }
    }
    if !diagnostics.is_empty() {
        diagnostics.truncate(MAX_WORKFLOW_GRAPH_DIAGNOSTICS);
        return Err(diagnostics);
    }
    validate_json_schema(input_schema, "graph.nodes.inputSchema", &mut diagnostics);
    validate_json_instance(
        input_schema,
        &assembled,
        "graph.nodes.input",
        0,
        &mut diagnostics,
    );
    if diagnostics.is_empty() {
        Ok(assembled)
    } else {
        diagnostics.truncate(MAX_WORKFLOW_GRAPH_DIAGNOSTICS);
        Err(diagnostics)
    }
}

/// Parse a node's JSON output and enforce its declared output schema. Legacy
/// version 2 agents retain their text output contract.
pub fn validate_workflow_node_output(
    node: &WorkflowNode,
    raw: &str,
) -> Result<Value, Vec<WorkflowGraphDiagnostic>> {
    if node.output_schema.is_none()
        && matches!(
            node.capability,
            WorkflowGraphCapability::Function
                | WorkflowGraphCapability::AgentSession
                | WorkflowGraphCapability::Script
        )
    {
        return Err(vec![WorkflowGraphDiagnostic::new(
            "node_output_schema_required",
            "graph.nodes.outputSchema",
        )]);
    }
    if node.output_schema.is_none() {
        return Ok(Value::String(raw.to_owned()));
    }
    let value = serde_json::from_str::<Value>(raw).map_err(|_| {
        vec![WorkflowGraphDiagnostic::new(
            "node_output_json_invalid",
            "graph.nodes.output",
        )]
    })?;
    let mut diagnostics = Vec::new();
    if let Some(schema) = &node.output_schema {
        validate_json_schema(schema, "graph.nodes.outputSchema", &mut diagnostics);
        validate_json_instance(schema, &value, "graph.nodes.output", 0, &mut diagnostics);
    }
    if diagnostics.is_empty() {
        Ok(value)
    } else {
        diagnostics.truncate(MAX_WORKFLOW_GRAPH_DIAGNOSTICS);
        Err(diagnostics)
    }
}

fn validate_v3_node(node: &WorkflowNode, path: &str, out: &mut Vec<WorkflowGraphDiagnostic>) {
    match node.capability {
        WorkflowGraphCapability::Function => {
            if !node.function.as_deref().is_some_and(is_graph_id) {
                push(out, "function_id_invalid", format!("{path}.function"));
            }
            if node.agent_id.is_some() {
                push(out, "node_field_incompatible", format!("{path}.agentId"));
            }
            if !node.instructions.trim().is_empty() {
                push(
                    out,
                    "node_field_incompatible",
                    format!("{path}.instructions"),
                );
            }
        }
        WorkflowGraphCapability::AgentSession => {
            if node.function.is_some() {
                push(out, "node_field_incompatible", format!("{path}.function"));
            }
            if node.instructions.trim().is_empty()
                || node.instructions.len() > MAX_WORKFLOW_GRAPH_TEXT_BYTES
            {
                push(out, "instructions_invalid", format!("{path}.instructions"));
            }
        }
        WorkflowGraphCapability::Agent => {
            if node.function.is_some() {
                push(out, "node_field_incompatible", format!("{path}.function"));
            }
            if node.instructions.trim().is_empty()
                || node.instructions.len() > MAX_WORKFLOW_GRAPH_TEXT_BYTES
            {
                push(out, "instructions_invalid", format!("{path}.instructions"));
            }
        }
        WorkflowGraphCapability::Script => {
            push(out, "capability_requires_v4", format!("{path}.capability"));
        }
    }
    if !node.inputs.is_empty() || !node.outputs.is_empty() {
        push(out, "legacy_io_requires_v2", path);
    }
    match &node.input_schema {
        Some(schema) => validate_json_schema(schema, &format!("{path}.inputSchema"), out),
        None => push(
            out,
            "node_input_schema_required",
            format!("{path}.inputSchema"),
        ),
    }
    match &node.output_schema {
        Some(schema) => validate_json_schema(schema, &format!("{path}.outputSchema"), out),
        None => push(
            out,
            "node_output_schema_required",
            format!("{path}.outputSchema"),
        ),
    }
}

fn validate_v4_node(node: &WorkflowNode, path: &str, out: &mut Vec<WorkflowGraphDiagnostic>) {
    if node.capability != WorkflowGraphCapability::Script {
        push(
            out,
            "script_capability_required",
            format!("{path}.capability"),
        );
    }
    if node.agent_id.is_some() || node.function.is_some() {
        push(out, "node_field_incompatible", path);
    }
    match &node.script {
        Some(script)
            if !script.source.trim().is_empty()
                && script.source.len() <= MAX_WORKFLOW_SCRIPT_SOURCE_BYTES => {}
        Some(_) => push(
            out,
            "script_source_invalid",
            format!("{path}.script.source"),
        ),
        None => push(out, "script_required", format!("{path}.script")),
    }
    match &node.validator {
        Some(validator) => validate_validator(validator, &format!("{path}.validator"), out),
        None => push(out, "node_validator_required", format!("{path}.validator")),
    }
    if !node.inputs.is_empty() || !node.outputs.is_empty() {
        push(out, "legacy_io_requires_v2", path);
    }
    match &node.input_schema {
        Some(schema) => {
            validate_json_schema(schema, &format!("{path}.inputSchema"), out);
            if schema.get("type").and_then(Value::as_str) != Some("object") {
                push(
                    out,
                    "node_schema_must_be_object",
                    format!("{path}.inputSchema.type"),
                );
            }
        }
        None => push(
            out,
            "node_input_schema_required",
            format!("{path}.inputSchema"),
        ),
    }
    match &node.output_schema {
        Some(schema) => {
            validate_json_schema(schema, &format!("{path}.outputSchema"), out);
            if schema.get("type").and_then(Value::as_str) != Some("object") {
                push(
                    out,
                    "node_schema_must_be_object",
                    format!("{path}.outputSchema.type"),
                );
            }
        }
        None => push(
            out,
            "node_output_schema_required",
            format!("{path}.outputSchema"),
        ),
    }
}

fn validate_validator(
    validator: &WorkflowValidator,
    path: &str,
    out: &mut Vec<WorkflowGraphDiagnostic>,
) {
    if validator.source.trim().is_empty()
        || validator.source.len() > MAX_WORKFLOW_SCRIPT_SOURCE_BYTES
    {
        push(out, "validator_source_invalid", format!("{path}.source"));
    }
    if validator.criteria.is_empty() {
        push(
            out,
            "validator_criteria_required",
            format!("{path}.criteria"),
        );
    } else if validator.criteria.len() > MAX_WORKFLOW_GRAPH_CRITERIA {
        push(out, "graph_size_exceeded", format!("{path}.criteria"));
    }
    let mut criteria = HashSet::new();
    for (index, criterion) in validator.criteria.iter().enumerate() {
        if criterion.len() > MAX_WORKFLOW_GRAPH_CRITERION_BYTES || criterion.trim().is_empty() {
            push(
                out,
                "validator_criterion_invalid",
                format!("{path}.criteria[{index}]"),
            );
        }
        if !criteria.insert(criterion.trim()) {
            push(
                out,
                "validator_criterion_duplicate",
                format!("{path}.criteria[{index}]"),
            );
        }
    }
}

fn validate_graph_edges(
    graph: &WorkflowGraph,
    node_index: &HashMap<&str, usize>,
    out: &mut Vec<WorkflowGraphDiagnostic>,
) {
    if graph.edges.len() > MAX_WORKFLOW_GRAPH_NODES * MAX_WORKFLOW_GRAPH_NODES {
        push(out, "graph_size_exceeded", "graph.edges");
        return;
    }
    let mut edge_pairs = HashSet::new();
    let mut incoming: Vec<HashSet<&str>> = vec![HashSet::new(); graph.nodes.len()];
    let mut targets: Vec<Vec<(Vec<String>, usize)>> = vec![Vec::new(); graph.nodes.len()];
    for (edge_index, edge) in graph.edges.iter().enumerate() {
        let path = format!("graph.edges[{edge_index}]");
        let Some(&target) = node_index.get(edge.to.as_str()) else {
            push(out, "edge_target_missing", format!("{path}.to"));
            continue;
        };
        let source_index = if edge.from == WORKFLOW_GRAPH_INPUT_NODE_ID {
            None
        } else if let Some(&index) = node_index.get(edge.from.as_str()) {
            Some(index)
        } else {
            push(out, "edge_source_missing", format!("{path}.from"));
            continue;
        };
        if source_index == Some(target) {
            push(out, "dependency_cycle", path.clone());
        }
        if !edge_pairs.insert((edge.from.as_str(), edge.to.as_str())) {
            push(out, "edge_duplicate", path.clone());
        }
        if let Some(source) = source_index {
            incoming[target].insert(graph.nodes[source].id.as_str());
        } else if graph.input_schema.is_none() {
            push(out, "graph_input_schema_required", "graph.inputSchema");
        }
        if edge.mappings.len() > MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE {
            push(out, "graph_size_exceeded", format!("{path}.mappings"));
            continue;
        }
        for (mapping_index, mapping) in edge.mappings.iter().enumerate() {
            let mapping_path = format!("{path}.mappings[{mapping_index}]");
            let Some(source_pointer) = parse_json_pointer(&mapping.from_pointer) else {
                push(
                    out,
                    "json_pointer_invalid",
                    format!("{mapping_path}.fromPointer"),
                );
                continue;
            };
            let Some(target_pointer) = parse_json_pointer(&mapping.to_pointer) else {
                push(
                    out,
                    "json_pointer_invalid",
                    format!("{mapping_path}.toPointer"),
                );
                continue;
            };
            for (existing, existing_index) in &targets[target] {
                if pointer_paths_overlap(existing, &target_pointer) {
                    push(
                        out,
                        "mapping_target_overlap",
                        format!("graph.edges[{existing_index}].mappings"),
                    );
                    break;
                }
            }
            targets[target].push((target_pointer, edge_index));
            let _ = source_pointer;
        }
    }
    for (target_index, node) in graph.nodes.iter().enumerate() {
        let declared: HashSet<_> = node.depends_on.iter().map(String::as_str).collect();
        if incoming[target_index] != declared {
            push(
                out,
                "edge_dependency_mismatch",
                format!("graph.nodes[{target_index}].dependsOn"),
            );
        }
    }
}

const SUPPORTED_SCHEMA_KEYWORDS: &[&str] = &[
    "$schema",
    "type",
    "properties",
    "required",
    "items",
    "additionalProperties",
    "enum",
    "const",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "minProperties",
    "maxProperties",
    "title",
    "description",
    "default",
];

fn validate_json_schema(schema: &Value, path: &str, out: &mut Vec<WorkflowGraphDiagnostic>) {
    validate_json_schema_at(schema, path, 0, out);
}

fn validate_json_schema_at(
    schema: &Value,
    path: &str,
    depth: usize,
    out: &mut Vec<WorkflowGraphDiagnostic>,
) {
    if depth > MAX_WORKFLOW_JSON_SCHEMA_DEPTH {
        push(out, "schema_depth_exceeded", path);
        return;
    }
    let Some(object) = schema.as_object() else {
        push(out, "schema_invalid", path);
        return;
    };
    for keyword in object.keys() {
        if !SUPPORTED_SCHEMA_KEYWORDS.contains(&keyword.as_str()) {
            push(
                out,
                "schema_keyword_unsupported",
                format!("{path}.{keyword}"),
            );
        }
    }
    if object
        .get("$schema")
        .is_some_and(|value| value.as_str() != Some("https://json-schema.org/draft/2020-12/schema"))
    {
        push(out, "schema_dialect_unsupported", format!("{path}.$schema"));
    }
    match object.get("type") {
        Some(Value::String(kind)) if is_schema_type(kind) => {}
        Some(Value::Array(types))
            if !types.is_empty()
                && types
                    .iter()
                    .all(|kind| kind.as_str().is_some_and(is_schema_type))
                && types
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<HashSet<_>>()
                    .len()
                    == types.len() => {}
        _ => push(out, "schema_type_invalid", format!("{path}.type")),
    }
    if let Some(properties) = object.get("properties") {
        if let Some(properties) = properties.as_object() {
            for nested in properties.values() {
                validate_json_schema_at(nested, &format!("{path}.properties"), depth + 1, out);
            }
        } else {
            push(out, "schema_invalid", format!("{path}.properties"));
        }
    }
    if let Some(items) = object.get("items") {
        validate_json_schema_at(items, &format!("{path}.items"), depth + 1, out);
    }
    if let Some(additional) = object.get("additionalProperties") {
        if !additional.is_boolean() {
            validate_json_schema_at(
                additional,
                &format!("{path}.additionalProperties"),
                depth + 1,
                out,
            );
        }
    }
    if let Some(required) = object.get("required") {
        let Some(items) = required.as_array() else {
            push(out, "schema_invalid", format!("{path}.required"));
            return;
        };
        let mut seen = HashSet::new();
        for (index, item) in items.iter().enumerate() {
            let Some(name) = item.as_str() else {
                push(out, "schema_invalid", format!("{path}.required[{index}]"));
                continue;
            };
            if !seen.insert(name) {
                push(
                    out,
                    "schema_required_duplicate",
                    format!("{path}.required[{index}]"),
                );
            }
        }
    }
    if let Some(value) = object.get("enum") {
        if value.as_array().is_none_or(Vec::is_empty) {
            push(out, "schema_invalid", format!("{path}.enum"));
        }
    }
    for keyword in [
        "minLength",
        "maxLength",
        "minItems",
        "maxItems",
        "minProperties",
        "maxProperties",
    ] {
        if object
            .get(keyword)
            .is_some_and(|value| value.as_u64().is_none())
        {
            push(
                out,
                "schema_constraint_invalid",
                format!("{path}.{keyword}"),
            );
        }
    }
    for keyword in ["minimum", "maximum"] {
        if object
            .get(keyword)
            .is_some_and(|value| value.as_f64().is_none())
        {
            push(
                out,
                "schema_constraint_invalid",
                format!("{path}.{keyword}"),
            );
        }
    }
    for (minimum, maximum) in [
        ("minLength", "maxLength"),
        ("minItems", "maxItems"),
        ("minProperties", "maxProperties"),
    ] {
        if object
            .get(minimum)
            .and_then(Value::as_u64)
            .zip(object.get(maximum).and_then(Value::as_u64))
            .is_some_and(|(min, max)| min > max)
        {
            push(out, "schema_constraints_inconsistent", path);
        }
    }
    if object
        .get("minimum")
        .and_then(Value::as_f64)
        .zip(object.get("maximum").and_then(Value::as_f64))
        .is_some_and(|(min, max)| min > max)
    {
        push(out, "schema_constraints_inconsistent", path);
    }
}

fn validate_json_instance(
    schema: &Value,
    instance: &Value,
    path: &str,
    depth: usize,
    out: &mut Vec<WorkflowGraphDiagnostic>,
) {
    if depth > MAX_WORKFLOW_JSON_SCHEMA_DEPTH {
        push(out, "schema_depth_exceeded", path);
        return;
    }
    let Some(object) = schema.as_object() else {
        push(out, "schema_invalid", path);
        return;
    };
    let matches_type = match object.get("type") {
        Some(Value::String(kind)) => instance_matches_type(instance, kind),
        Some(Value::Array(types)) => types
            .iter()
            .filter_map(Value::as_str)
            .any(|kind| instance_matches_type(instance, kind)),
        _ => false,
    };
    if !matches_type {
        push(out, "schema_type_mismatch", path);
        return;
    }
    if object
        .get("const")
        .is_some_and(|expected| expected != instance)
        || object
            .get("enum")
            .and_then(Value::as_array)
            .is_some_and(|allowed| !allowed.contains(instance))
    {
        push(out, "schema_value_mismatch", path);
    }
    if let Some(text) = instance.as_str() {
        let length = text.chars().count() as u64;
        if object
            .get("minLength")
            .and_then(Value::as_u64)
            .is_some_and(|minimum| length < minimum)
            || object
                .get("maxLength")
                .and_then(Value::as_u64)
                .is_some_and(|maximum| length > maximum)
        {
            push(out, "schema_string_length_invalid", path);
        }
    }
    if let Some(number) = instance.as_f64() {
        if object
            .get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|minimum| number < minimum)
            || object
                .get("maximum")
                .and_then(Value::as_f64)
                .is_some_and(|maximum| number > maximum)
        {
            push(out, "schema_number_range_invalid", path);
        }
    }
    if let Some(items) = instance.as_array() {
        if object
            .get("minItems")
            .and_then(Value::as_u64)
            .is_some_and(|minimum| (items.len() as u64) < minimum)
            || object
                .get("maxItems")
                .and_then(Value::as_u64)
                .is_some_and(|maximum| (items.len() as u64) > maximum)
        {
            push(out, "schema_array_length_invalid", path);
        }
        if let Some(item_schema) = object.get("items") {
            for (index, item) in items.iter().enumerate() {
                validate_json_instance(
                    item_schema,
                    item,
                    &format!("{path}[{index}]"),
                    depth + 1,
                    out,
                );
            }
        }
    }
    if let Some(properties) = instance.as_object() {
        if object
            .get("minProperties")
            .and_then(Value::as_u64)
            .is_some_and(|minimum| (properties.len() as u64) < minimum)
            || object
                .get("maxProperties")
                .and_then(Value::as_u64)
                .is_some_and(|maximum| (properties.len() as u64) > maximum)
        {
            push(out, "schema_object_size_invalid", path);
        }
        if let Some(required) = object.get("required").and_then(Value::as_array) {
            for (index, name) in required.iter().enumerate() {
                if name
                    .as_str()
                    .is_some_and(|name| !properties.contains_key(name))
                {
                    push(
                        out,
                        "schema_required_missing",
                        format!("{path}.required[{index}]"),
                    );
                }
            }
        }
        if let Some(property_schemas) = object.get("properties").and_then(Value::as_object) {
            for (name, nested) in property_schemas {
                if let Some(value) = properties.get(name) {
                    validate_json_instance(
                        nested,
                        value,
                        &format!("{path}.properties"),
                        depth + 1,
                        out,
                    );
                }
            }
        }
        for (name, value) in properties {
            if object
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|known| known.contains_key(name))
            {
                continue;
            }
            match object.get("additionalProperties") {
                Some(Value::Bool(false)) => push(out, "schema_property_unsupported", path),
                Some(schema) if !schema.is_boolean() => validate_json_instance(
                    schema,
                    value,
                    &format!("{path}.additionalProperties"),
                    depth + 1,
                    out,
                ),
                _ => {}
            }
        }
    }
    out.truncate(MAX_WORKFLOW_GRAPH_DIAGNOSTICS);
}

fn is_schema_type(kind: &str) -> bool {
    matches!(
        kind,
        "object" | "array" | "string" | "number" | "integer" | "boolean" | "null"
    )
}

fn instance_matches_type(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn parse_json_pointer(pointer: &str) -> Option<Vec<String>> {
    if pointer.is_empty() {
        return Some(Vec::new());
    }
    let rest = pointer.strip_prefix('/')?;
    rest.split('/')
        .map(|segment| {
            let mut unescaped = String::with_capacity(segment.len());
            let mut chars = segment.chars();
            while let Some(character) = chars.next() {
                if character == '~' {
                    match chars.next()? {
                        '0' => unescaped.push('~'),
                        '1' => unescaped.push('/'),
                        _ => return None,
                    }
                } else {
                    unescaped.push(character);
                }
            }
            Some(unescaped)
        })
        .collect()
}

fn pointer_paths_overlap(left: &[String], right: &[String]) -> bool {
    let common = left.len().min(right.len());
    left[..common] == right[..common]
}

fn resolve_json_pointer<'a>(value: &'a Value, pointer: &str) -> Option<&'a Value> {
    let mut current = value;
    for segment in parse_json_pointer(pointer)? {
        current = match current {
            Value::Object(object) => object.get(&segment)?,
            Value::Array(array) => array.get(parse_array_index(&segment)?)?,
            _ => return None,
        };
    }
    Some(current)
}

fn set_json_pointer(root: &mut Value, pointer: &str, replacement: Value) -> Result<(), ()> {
    let segments = parse_json_pointer(pointer).ok_or(())?;
    set_json_pointer_at(root, &segments, replacement)
}

fn set_json_pointer_at(
    root: &mut Value,
    segments: &[String],
    replacement: Value,
) -> Result<(), ()> {
    let Some((segment, rest)) = segments.split_first() else {
        *root = replacement;
        return Ok(());
    };
    match root {
        Value::Object(object) if rest.is_empty() => {
            object.insert(segment.clone(), replacement);
            Ok(())
        }
        Value::Object(object) => {
            let child = object
                .entry(segment.clone())
                .or_insert_with(|| Value::Object(Default::default()));
            set_json_pointer_at(child, rest, replacement)
        }
        Value::Array(array) => {
            let index = parse_array_index(segment).ok_or(())?;
            let child = array.get_mut(index).ok_or(())?;
            if rest.is_empty() {
                *child = replacement;
                Ok(())
            } else {
                set_json_pointer_at(child, rest, replacement)
            }
        }
        _ => Err(()),
    }
}

fn parse_array_index(segment: &str) -> Option<usize> {
    if segment.is_empty() || (segment.len() > 1 && segment.starts_with('0')) {
        return None;
    }
    segment.parse().ok()
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

fn is_empty_object(value: &Value) -> bool {
    value.as_object().is_some_and(|object| object.is_empty())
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
    let domain = if graph.schema_version == 2 {
        "workflow_graph_v2"
    } else if graph.schema_version == 4 {
        "workflow_graph_v4"
    } else {
        "workflow_graph_v3"
    };
    super::command_digest(domain, graph)
}

/// JSON Schema for request/tool consumers. Runtime validation remains authoritative.
pub fn workflow_graph_schema() -> Value {
    let id = json!({
        "type": "string",
        "minLength": 1,
        "maxLength": 64,
        "pattern": "^[a-z0-9][a-z0-9_.-]*$"
    });
    let common_properties = json!({
        "objective": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_TEXT_BYTES},
        "criteria": {
            "type": "array", "minItems": 1, "uniqueItems": true,
            "maxItems": MAX_WORKFLOW_GRAPH_CRITERIA,
            "items": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_CRITERION_BYTES}
        },
        "maxConcurrency": {"type": "integer", "minimum": 1, "maximum": MAX_WORKFLOW_GRAPH_CONCURRENCY},
        "specs": {
            "type": "array",
            "description": "Approved Spec revisions this Workflow implements. Every criterion of each must be covered by a node or listed in outOfScope.",
            "items": {
                "type": "object", "additionalProperties": false, "required": ["slug", "revision"],
                "properties": {
                    "slug": id,
                    "revision": {"type": "integer", "minimum": 1},
                    "outOfScope": {"type": "array", "uniqueItems": true, "items": {"type": "string", "pattern": "^AC-[0-9]+$"}}
                }
            }
        }
    });
    let common_node_properties = json!({
        "id": id,
        "agentId": id,
        "instructions": {"type": "string", "maxLength": MAX_WORKFLOW_GRAPH_TEXT_BYTES},
        "dependsOn": {"type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE, "uniqueItems": true, "items": id},
        "inputs": {"type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE, "uniqueItems": true, "items": id},
        "outputs": {"type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE, "uniqueItems": true, "items": id},
        "timeoutSeconds": {"type": "integer", "minimum": 1, "maximum": MAX_WORKFLOW_GRAPH_NODE_TIMEOUT_SECONDS},
        "maxAttempts": {"type": "integer", "minimum": 1, "maximum": MAX_WORKFLOW_GRAPH_NODE_ATTEMPTS},
        "covers": {"type": "array", "uniqueItems": true, "items": {"type": "string", "pattern": "^[a-z0-9][a-z0-9_.-]*#AC-[0-9]+$"}}
    });
    let mut v2_node_properties = common_node_properties.clone();
    v2_node_properties["capability"] = json!({"const": "agent", "description": "Runs without tools: transforms only the text in its instructions and upstream outputs."});
    v2_node_properties["instructions"] =
        json!({"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_TEXT_BYTES});
    let v2_node = json!({
        "type": "object", "additionalProperties": false,
        "required": ["id", "capability", "instructions", "dependsOn", "inputs", "outputs", "timeoutSeconds", "maxAttempts"],
        "properties": v2_node_properties
    });
    let mut v3_node_properties = common_node_properties.clone();
    v3_node_properties["capability"] = json!({"enum": ["agent", "function", "agent_session"]});
    v3_node_properties["function"] = id.clone();
    v3_node_properties["inputSchema"] = json!({
        "type": "object",
        "description": "JSON Schema using type, properties, required, items, additionalProperties, enum, const, and the supported size and numeric bounds."
    });
    v3_node_properties["outputSchema"] = v3_node_properties["inputSchema"].clone();
    v3_node_properties["arguments"] = json!({});
    let v3_node = json!({
        "type": "object", "additionalProperties": false,
        "required": ["id", "capability", "instructions", "dependsOn", "inputSchema", "outputSchema", "timeoutSeconds", "maxAttempts"],
        "properties": v3_node_properties,
        "oneOf": [
            {"properties": {"capability": {"const": "function"}, "function": id, "instructions": {"const": ""}}, "required": ["function"], "not": {"required": ["agentId"]}},
            {"properties": {"capability": {"const": "agent_session", "description": "Runs the `agentId` teammate with its tools inside the bound Project and returns one JSON value matching `outputSchema`. Use for reading, listing or writing files, commands and search."}, "instructions": {"type": "string", "minLength": 1}}, "required": ["agentId"], "not": {"required": ["function"]}},
            {"properties": {"capability": {"const": "agent"}, "instructions": {"type": "string", "minLength": 1}}, "not": {"required": ["function"]}}
        ]
    });
    let validator_schema = json!({
        "type": "object", "additionalProperties": false,
        "required": ["source", "criteria"],
        "properties": {
            "source": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_SCRIPT_SOURCE_BYTES},
            "criteria": {
                "type": "array", "minItems": 1,
                "maxItems": MAX_WORKFLOW_GRAPH_CRITERIA,
                "uniqueItems": true,
                "items": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_GRAPH_CRITERION_BYTES}
            }
        }
    });
    let mut v4_node_properties = common_node_properties;
    v4_node_properties["capability"] = json!({"const": "script"});
    v4_node_properties["script"] = json!({
        "type": "object", "additionalProperties": false, "required": ["source"],
        "properties": {
            "source": {"type": "string", "minLength": 1, "maxLength": MAX_WORKFLOW_SCRIPT_SOURCE_BYTES}
        }
    });
    v4_node_properties["validator"] = validator_schema.clone();
    v4_node_properties["instructions"] =
        json!({"type": "string", "maxLength": MAX_WORKFLOW_GRAPH_TEXT_BYTES});
    v4_node_properties["inputSchema"] = json!({
        "type": "object",
        "description": "JSON Schema for an object input using the supported strict subset."
    });
    v4_node_properties["outputSchema"] = json!({
        "type": "object",
        "description": "JSON Schema for an object output using the supported strict subset."
    });
    v4_node_properties["arguments"] = json!({"type": "object"});
    let v4_node = json!({
        "type": "object", "additionalProperties": false,
        "required": ["id", "capability", "script", "validator", "instructions", "dependsOn", "inputSchema", "outputSchema", "timeoutSeconds", "maxAttempts"],
        "properties": v4_node_properties,
        "not": {"required": ["agentId"]}
    });
    let mut v2_properties = common_properties.clone();
    v2_properties["schemaVersion"] = json!({"const": 2, "description": "Content-only graphs whose nodes have no tools; use schemaVersion 3 `agent_session` nodes for file, command or search work."});
    v2_properties["nodes"] = json!({"type": "array", "minItems": 1, "maxItems": MAX_WORKFLOW_GRAPH_NODES, "items": v2_node});
    let v2 = json!({
        "type": "object", "additionalProperties": false,
        "required": ["schemaVersion", "objective", "criteria", "nodes", "maxConcurrency"],
        "properties": v2_properties
    });
    let mut v3_properties = common_properties.clone();
    v3_properties["schemaVersion"] = json!({"const": 3});
    v3_properties["input"] = json!({});
    v3_properties["inputSchema"] = json!({
        "type": "object",
        "description": "JSON Schema for the graph input using the supported strict subset."
    });
    v3_properties["nodes"] = json!({"type": "array", "minItems": 1, "maxItems": MAX_WORKFLOW_GRAPH_NODES, "items": v3_node});
    let edges_schema = json!({
        "type": "array", "maxItems": MAX_WORKFLOW_GRAPH_NODES * MAX_WORKFLOW_GRAPH_NODES,
        "items": {
            "type": "object", "additionalProperties": false, "required": ["from", "to", "mappings"],
            "properties": {
                "from": {"type": "string", "minLength": 1, "maxLength": 64},
                "to": id,
                "mappings": {
                    "type": "array", "maxItems": MAX_WORKFLOW_GRAPH_REFERENCES_PER_NODE,
                    "items": {
                        "type": "object", "additionalProperties": false, "required": ["fromPointer", "toPointer"],
                        "properties": {
                            "fromPointer": {"type": "string", "pattern": "^(|/.*)$"},
                            "toPointer": {"type": "string", "pattern": "^(|/.*)$"}
                        }
                    }
                }
            }
        }
    });
    v3_properties["edges"] = edges_schema.clone();
    let v3 = json!({
        "type": "object", "additionalProperties": false,
        "required": ["schemaVersion", "objective", "criteria", "nodes", "maxConcurrency", "edges"],
        "properties": v3_properties
    });
    let mut v4_properties = common_properties;
    v4_properties["schemaVersion"] = json!({"const": 4});
    v4_properties["validator"] = validator_schema;
    v4_properties["input"] = json!({});
    v4_properties["inputSchema"] = json!({
        "type": "object",
        "description": "JSON Schema for the graph input using the supported strict subset."
    });
    v4_properties["nodes"] = json!({"type": "array", "minItems": 1, "maxItems": MAX_WORKFLOW_GRAPH_NODES, "items": v4_node});
    v4_properties["edges"] = edges_schema;
    let v4 = json!({
        "type": "object", "additionalProperties": false,
        "required": ["schemaVersion", "objective", "criteria", "validator", "nodes", "maxConcurrency", "edges"],
        "properties": v4_properties
    });
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "oneOf": [v2, v3, v4]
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
