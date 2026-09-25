//! Validate a typed plan against the Work's pinned policy and remaining budget.
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use super::plan::{PlanDiagnostic, PlanRole, PlanV1, MAX_PLAN_DIAGNOSTICS};

/// The only model a fixture planner may request for a downstream stage.
pub const FIXTURE_MODEL: &str = "fixture-model";
const MAX_INSTRUCTION_BYTES: usize = 8192;
const MAX_REFS_PER_NODE: usize = 64;
const MAX_REF_BYTES: usize = 512;

/// Immutable Work inputs a plan must fit. Built from the admitted policy snapshot.
pub struct PlanContext<'a> {
    pub has_objective: bool,
    pub criteria_count: usize,
    pub approved_tests: &'a [String],
    pub editable_paths: &'a [PathBuf],
    pub required_inputs: &'a [PathBuf],
    pub max_plan_nodes: u32,
    pub max_attempts: u32,
    pub max_planning_attempts: u32,
    pub remaining_seconds: u64,
}

/// Return every finding (bounded). An empty result means the plan is admissible.
pub fn validate_plan(plan: &PlanV1, ctx: &PlanContext<'_>) -> Vec<PlanDiagnostic> {
    let mut out = Vec::new();
    let objective = if ctx.has_objective {
        "work.objective"
    } else {
        "work.request"
    };
    if plan.objective_ref != objective {
        out.push(PlanDiagnostic::new(
            "objective_ref_invalid",
            "plan.objectiveRef",
        ));
    }
    validate_criteria(plan, ctx, &mut out);
    validate_limits(plan, ctx, &mut out);
    if plan.nodes.is_empty() {
        out.push(PlanDiagnostic::new("plan_empty", "plan.nodes"));
    }
    if plan.nodes.len() > ctx.max_plan_nodes as usize {
        out.push(PlanDiagnostic::new("plan_size_exceeded", "plan.nodes"));
        out.truncate(MAX_PLAN_DIAGNOSTICS);
        return out;
    }
    let index = node_index(plan, &mut out);
    let order = serial_order(plan, &index, &mut out);
    if let Some(order) = &order {
        validate_stages(plan, order, &mut out);
    }
    let mut outputs = HashSet::new();
    let mut total_seconds = 0_u64;
    for (i, node) in plan.nodes.iter().enumerate() {
        let path = format!("plan.nodes[{i}]");
        if node.instructions.trim().is_empty() || node.instructions.len() > MAX_INSTRUCTION_BYTES {
            out.push(PlanDiagnostic::new(
                "instructions_invalid",
                format!("{path}.instructions"),
            ));
        }
        if node
            .requirements
            .model
            .as_deref()
            .is_some_and(|model| model != FIXTURE_MODEL)
        {
            out.push(PlanDiagnostic::new(
                "model_unsupported",
                format!("{path}.requirements.model"),
            ));
        }
        if node.timeout_seconds == 0 || node.timeout_seconds > ctx.remaining_seconds {
            out.push(PlanDiagnostic::new(
                "time_limit_exceeded",
                format!("{path}.timeoutSeconds"),
            ));
        }
        total_seconds = total_seconds.saturating_add(node.timeout_seconds);
        if node.max_attempts == 0 || node.max_attempts > ctx.max_attempts {
            out.push(PlanDiagnostic::new(
                "attempt_limit_invalid",
                format!("{path}.maxAttempts"),
            ));
        }
        if [
            &node.inputs,
            &node.outputs,
            &node.test_refs,
            &node.depends_on,
        ]
        .iter()
        .any(|refs| refs.len() > MAX_REFS_PER_NODE)
        {
            out.push(PlanDiagnostic::new("plan_size_exceeded", path.clone()));
            continue;
        }
        validate_tests(node.role, &node.test_refs, ctx, &path, &mut out);
        let ancestors = order
            .as_ref()
            .map(|order| ancestors_of(i, order, plan))
            .unwrap_or_default();
        for (j, input) in node.inputs.iter().enumerate() {
            if let Some(code) = input_error(input, &ancestors, ctx) {
                out.push(PlanDiagnostic::new(code, format!("{path}.inputs[{j}]")));
            }
        }
        for (j, output) in node.outputs.iter().enumerate() {
            let at = format!("{path}.outputs[{j}]");
            if let Some(code) = output_error(node.role, output, ctx) {
                out.push(PlanDiagnostic::new(code, at));
            } else if !outputs.insert(output.as_str()) {
                out.push(PlanDiagnostic::new("output_provenance_ambiguous", at));
            }
        }
    }
    if total_seconds > ctx.remaining_seconds {
        out.push(PlanDiagnostic::new("time_limit_exceeded", "plan.nodes"));
    }
    out.truncate(MAX_PLAN_DIAGNOSTICS);
    out
}

fn validate_criteria(plan: &PlanV1, ctx: &PlanContext<'_>, out: &mut Vec<PlanDiagnostic>) {
    let mut covered = HashSet::new();
    for (i, reference) in plan.criteria_refs.iter().enumerate() {
        match reference
            .strip_prefix("criterion:")
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n < ctx.criteria_count)
        {
            Some(n) => {
                covered.insert(n);
            }
            None => out.push(PlanDiagnostic::new(
                "criteria_ref_unknown",
                format!("plan.criteriaRefs[{i}]"),
            )),
        }
    }
    if covered.len() != ctx.criteria_count || !plan.completion_policy.require_all_criteria {
        out.push(PlanDiagnostic::new(
            "criteria_downgraded",
            "plan.criteriaRefs",
        ));
    }
    let stages: HashSet<_> = plan.completion_policy.required_stages.iter().collect();
    if ![PlanRole::Code, PlanRole::Test, PlanRole::Review]
        .iter()
        .all(|role| stages.contains(role))
    {
        out.push(PlanDiagnostic::new(
            "completion_policy_weakened",
            "plan.completionPolicy.requiredStages",
        ));
    }
}

fn validate_limits(plan: &PlanV1, ctx: &PlanContext<'_>, out: &mut Vec<PlanDiagnostic>) {
    // The current planning attempt already consumed one planning reservation.
    if plan.limits.max_replans >= ctx.max_planning_attempts {
        out.push(PlanDiagnostic::new(
            "replan_limit_invalid",
            "plan.limits.maxReplans",
        ));
    }
    if plan.limits.max_repair_attempts >= ctx.max_attempts {
        out.push(PlanDiagnostic::new(
            "repair_limit_invalid",
            "plan.limits.maxRepairAttempts",
        ));
    }
}

fn node_index<'a>(plan: &'a PlanV1, out: &mut Vec<PlanDiagnostic>) -> HashMap<&'a str, usize> {
    let mut index = HashMap::new();
    for (i, node) in plan.nodes.iter().enumerate() {
        if !is_node_id(&node.id) {
            out.push(PlanDiagnostic::new(
                "node_id_invalid",
                format!("plan.nodes[{i}].id"),
            ));
        } else if index.insert(node.id.as_str(), i).is_some() {
            out.push(PlanDiagnostic::new(
                "node_id_duplicate",
                format!("plan.nodes[{i}].id"),
            ));
        }
    }
    index
}

/// Resolve a strictly linear dependency chain. Returns node indices in execution order.
fn serial_order(
    plan: &PlanV1,
    index: &HashMap<&str, usize>,
    out: &mut Vec<PlanDiagnostic>,
) -> Option<Vec<usize>> {
    let before = out.len();
    let mut parent = vec![None; plan.nodes.len()];
    for (i, node) in plan.nodes.iter().enumerate() {
        for (j, dep) in node.depends_on.iter().enumerate() {
            let at = format!("plan.nodes[{i}].dependsOn[{j}]");
            match index.get(dep.as_str()) {
                None => out.push(PlanDiagnostic::new("dependency_missing", at)),
                Some(&d) if d == i => out.push(PlanDiagnostic::new("dependency_cycle", at)),
                Some(&d) => parent[i] = Some(d),
            }
        }
        if node.depends_on.len() > 1 {
            out.push(PlanDiagnostic::new(
                "plan_not_serial",
                format!("plan.nodes[{i}].dependsOn"),
            ));
        }
    }
    if out.len() > before || plan.nodes.is_empty() {
        return None;
    }
    // Walking parents from every node detects cycles regardless of chain shape.
    for start in 0..plan.nodes.len() {
        let (mut current, mut steps) = (start, 0);
        while let Some(p) = parent[current] {
            steps += 1;
            if steps > plan.nodes.len() {
                out.push(PlanDiagnostic::new(
                    "dependency_cycle",
                    format!("plan.nodes[{start}]"),
                ));
                return None;
            }
            current = p;
        }
    }
    let roots: Vec<_> = (0..plan.nodes.len())
        .filter(|i| parent[*i].is_none())
        .collect();
    let mut children = vec![Vec::new(); plan.nodes.len()];
    for (i, p) in parent.iter().enumerate() {
        if let Some(p) = p {
            children[*p].push(i);
        }
    }
    if roots.len() != 1 || children.iter().any(|c| c.len() > 1) {
        out.push(PlanDiagnostic::new("plan_not_serial", "plan.nodes"));
        return None;
    }
    let mut order = vec![roots[0]];
    while let Some(&next) = children[*order.last()?].first() {
        order.push(next);
    }
    Some(order)
}

fn validate_stages(plan: &PlanV1, order: &[usize], out: &mut Vec<PlanDiagnostic>) {
    let roles: Vec<_> = order.iter().map(|i| plan.nodes[*i].role).collect();
    let count = |role| roles.iter().filter(|r| **r == role).count();
    if count(PlanRole::Code) == 0 {
        out.push(PlanDiagnostic::new("code_stage_missing", "plan.nodes"));
    }
    if count(PlanRole::Test) == 0 {
        out.push(PlanDiagnostic::new("test_stage_missing", "plan.nodes"));
    }
    match count(PlanRole::Review) {
        0 => out.push(PlanDiagnostic::new("review_stage_missing", "plan.nodes")),
        1 => {}
        _ => out.push(PlanDiagnostic::new("review_stage_duplicate", "plan.nodes")),
    }
    // Serial pipeline: code+ then test+ then exactly one final review.
    let rank = |role: &PlanRole| match role {
        PlanRole::Code => 0,
        PlanRole::Test => 1,
        PlanRole::Review => 2,
    };
    if roles.windows(2).any(|w| rank(&w[0]) > rank(&w[1])) {
        out.push(PlanDiagnostic::new("stage_order_invalid", "plan.nodes"));
    }
}

fn validate_tests(
    role: PlanRole,
    refs: &[String],
    ctx: &PlanContext<'_>,
    path: &str,
    out: &mut Vec<PlanDiagnostic>,
) {
    if role != PlanRole::Test {
        if !refs.is_empty() {
            out.push(PlanDiagnostic::new(
                "test_ref_misplaced",
                format!("{path}.testRefs"),
            ));
        }
        return;
    }
    if refs.is_empty() {
        out.push(PlanDiagnostic::new(
            "test_refs_missing",
            format!("{path}.testRefs"),
        ));
    }
    for (j, reference) in refs.iter().enumerate() {
        if !ctx.approved_tests.iter().any(|id| id == reference) {
            out.push(PlanDiagnostic::new(
                "test_ref_unapproved",
                format!("{path}.testRefs[{j}]"),
            ));
        }
    }
}

fn ancestors_of<'a>(node: usize, order: &[usize], plan: &'a PlanV1) -> HashSet<&'a str> {
    let position = order.iter().position(|i| *i == node).unwrap_or(0);
    order[..position]
        .iter()
        .map(|i| plan.nodes[*i].id.as_str())
        .collect()
}

fn input_error(
    input: &str,
    ancestors: &HashSet<&str>,
    ctx: &PlanContext<'_>,
) -> Option<&'static str> {
    if input.len() > MAX_REF_BYTES {
        return Some("input_unregistered");
    }
    if let Some(node) = input.strip_prefix("node:") {
        return (!ancestors.contains(node)).then_some("input_unregistered");
    }
    let path = match input.strip_prefix("workspace:").map(relative_path) {
        Some(Some(path)) => path,
        Some(None) => return Some("scope_forbidden"),
        None => return Some("input_unregistered"),
    };
    let registered = ctx
        .editable_paths
        .iter()
        .chain(ctx.required_inputs)
        .any(|root| path.starts_with(root));
    (!registered).then_some("input_unregistered")
}

fn output_error(role: PlanRole, output: &str, ctx: &PlanContext<'_>) -> Option<&'static str> {
    if output.len() > MAX_REF_BYTES {
        return Some("output_invalid");
    }
    if let Some(name) = output.strip_prefix("artifact:") {
        return (!is_node_id(name)).then_some("output_invalid");
    }
    let Some(rest) = output.strip_prefix("workspace:") else {
        return Some("output_invalid");
    };
    // Only coding stages may write source; tests and review stay read-only.
    if role != PlanRole::Code {
        return Some("scope_forbidden");
    }
    match relative_path(rest) {
        Some(path) if ctx.editable_paths.iter().any(|root| path.starts_with(root)) => None,
        _ => Some("scope_forbidden"),
    }
}

/// Accept only a normal relative path without traversal, roots or separators ambiguity.
fn relative_path(value: &str) -> Option<PathBuf> {
    if value.is_empty() || value.contains(['\\', '\0']) {
        return None;
    }
    let path = Path::new(value);
    path.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| path.to_path_buf())
}

fn is_node_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}
