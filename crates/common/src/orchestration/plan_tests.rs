use std::path::PathBuf;

use serde_json::{json, Value};

use super::{parse_plan, parse_planner_reply, plan_digest, validate_plan, PlanContext};

fn valid() -> Value {
    json!({
        "schemaVersion": 1,
        "objectiveRef": "work.objective",
        "criteriaRefs": ["criterion:0"],
        "nodes": [
            {"id": "code-1", "role": "code", "instructions": "Fix the bug",
             "requirements": {"model": "fixture-model", "effort": "medium"},
             "inputs": ["workspace:src/lib.rs"], "outputs": ["workspace:src/lib.rs"],
             "timeoutSeconds": 60, "maxAttempts": 2},
            {"id": "test-1", "role": "test", "dependsOn": ["code-1"], "instructions": "Run unit",
             "requirements": {"effort": "low"}, "inputs": ["node:code-1"],
             "outputs": ["artifact:test-report"], "timeoutSeconds": 60, "maxAttempts": 1,
             "testRefs": ["unit"]},
            {"id": "review-1", "role": "review", "dependsOn": ["test-1"], "instructions": "Review",
             "requirements": {"effort": "high"}, "inputs": ["node:code-1", "node:test-1"],
             "timeoutSeconds": 60, "maxAttempts": 1}
        ],
        "limits": {"maxReplans": 1, "maxRepairAttempts": 1},
        "completionPolicy": {"requiredStages": ["code", "test", "review"], "requireAllCriteria": true}
    })
}

struct Fixture {
    tests: Vec<String>,
    editable: Vec<PathBuf>,
    inputs: Vec<PathBuf>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            tests: vec!["unit".into()],
            editable: vec![PathBuf::from("src")],
            inputs: vec![PathBuf::from("Cargo.toml")],
        }
    }
    fn ctx(&self) -> PlanContext<'_> {
        PlanContext {
            has_objective: true,
            criteria_count: 1,
            approved_tests: &self.tests,
            editable_paths: &self.editable,
            required_inputs: &self.inputs,
            max_plan_nodes: 16,
            max_attempts: 4,
            max_planning_attempts: 2,
            remaining_seconds: 600,
        }
    }
}

fn codes(value: &Value) -> Vec<&'static str> {
    let fixture = Fixture::new();
    match parse_plan(value) {
        Err(diagnostics) => diagnostics.into_iter().map(|d| d.code).collect(),
        Ok(plan) => validate_plan(&plan, &fixture.ctx())
            .into_iter()
            .map(|d| d.code)
            .collect(),
    }
}

#[test]
fn serial_code_test_review_plan_is_admissible_with_stable_digest() {
    let plan = parse_plan(&valid()).unwrap();
    assert!(validate_plan(&plan, &Fixture::new().ctx()).is_empty());
    let mut reordered: Value = serde_json::from_str(&valid().to_string()).unwrap();
    // Key order in the source cannot change canonical identity.
    reordered["nodes"][0] = json!({"maxAttempts": 2, "timeoutSeconds": 60,
        "outputs": ["workspace:src/lib.rs"], "inputs": ["workspace:src/lib.rs"],
        "requirements": {"effort": "medium", "model": "fixture-model"},
        "instructions": "Fix the bug", "role": "code", "id": "code-1"});
    let again = parse_plan(&reordered).unwrap();
    assert_eq!(plan_digest(&plan).unwrap(), plan_digest(&again).unwrap());
}

#[test]
fn missing_test_or_review_stage_is_rejected() {
    let mut plan = valid();
    plan["nodes"].as_array_mut().unwrap().pop();
    assert!(codes(&plan).contains(&"review_stage_missing"));

    let mut plan = valid();
    let nodes = plan["nodes"].as_array_mut().unwrap();
    nodes.remove(1);
    nodes[1]["dependsOn"] = json!(["code-1"]);
    nodes[1]["inputs"] = json!(["node:code-1"]);
    assert!(codes(&plan).contains(&"test_stage_missing"));
}

#[test]
fn cycles_missing_dependencies_and_parallel_branches_are_rejected() {
    let mut plan = valid();
    plan["nodes"][0]["dependsOn"] = json!(["review-1"]);
    assert!(codes(&plan).contains(&"dependency_cycle"));

    let mut plan = valid();
    plan["nodes"][1]["dependsOn"] = json!(["ghost"]);
    assert!(codes(&plan).contains(&"dependency_missing"));

    let mut plan = valid();
    plan["nodes"][2]["dependsOn"] = json!(["code-1"]);
    assert!(codes(&plan).contains(&"plan_not_serial"));

    let mut plan = valid();
    plan["nodes"][2]["role"] = json!("code");
    assert!(codes(&plan).contains(&"stage_order_invalid"));
}

#[test]
fn forbidden_commands_and_scope_escapes_are_rejected_without_echoing_content() {
    let mut plan = valid();
    plan["nodes"][1]["argv"] = json!(["rm", "-rf", "/SECRET_SENTINEL"]);
    let diagnostics = parse_plan(&plan).unwrap_err();
    assert_eq!(diagnostics[0].code, "forbidden_command");
    assert!(!serde_json::to_string(&diagnostics)
        .unwrap()
        .contains("SECRET_SENTINEL"));

    let mut plan = valid();
    plan["nodes"][0]["outputs"] = json!(["workspace:../outside"]);
    assert!(codes(&plan).contains(&"scope_forbidden"));

    let mut plan = valid();
    plan["nodes"][0]["outputs"] = json!(["workspace:docs/readme.md"]);
    assert!(codes(&plan).contains(&"scope_forbidden"));

    let mut plan = valid();
    plan["nodes"][2]["outputs"] = json!(["workspace:src/lib.rs"]);
    assert!(codes(&plan).contains(&"scope_forbidden"));

    let mut plan = valid();
    plan["nodes"][1]["testRefs"] = json!(["make-install"]);
    assert!(codes(&plan).contains(&"test_ref_unapproved"));

    let mut plan = valid();
    plan["nodes"][0]["inputs"] = json!(["workspace:secrets/key.pem"]);
    assert!(codes(&plan).contains(&"input_unregistered"));

    let mut plan = valid();
    plan["nodes"][0]["inputs"] = json!(["node:review-1"]);
    assert!(codes(&plan).contains(&"input_unregistered"));

    let mut plan = valid();
    plan["nodes"][1]["outputs"] = json!(["workspace:src/lib.rs"]);
    assert!(codes(&plan).contains(&"scope_forbidden"));
}

#[test]
fn downgraded_criteria_models_limits_and_size_are_rejected() {
    let mut plan = valid();
    plan["criteriaRefs"] = json!([]);
    assert!(codes(&plan).contains(&"criteria_downgraded"));

    let mut plan = valid();
    plan["completionPolicy"]["requireAllCriteria"] = json!(false);
    assert!(codes(&plan).contains(&"criteria_downgraded"));

    let mut plan = valid();
    plan["completionPolicy"]["requiredStages"] = json!(["code"]);
    assert!(codes(&plan).contains(&"completion_policy_weakened"));

    let mut plan = valid();
    plan["nodes"][0]["requirements"]["model"] = json!("vendor-large");
    assert!(codes(&plan).contains(&"model_unsupported"));

    let mut plan = valid();
    plan["nodes"][0]["timeoutSeconds"] = json!(601);
    assert!(codes(&plan).contains(&"time_limit_exceeded"));

    let mut plan = valid();
    plan["limits"]["maxReplans"] = json!(2);
    assert!(codes(&plan).contains(&"replan_limit_invalid"));

    let mut plan = valid();
    let node = plan["nodes"][0].clone();
    let nodes = plan["nodes"].as_array_mut().unwrap();
    for i in 0..16 {
        let mut extra = node.clone();
        extra["id"] = json!(format!("extra-{i}"));
        nodes.push(extra);
    }
    assert_eq!(codes(&plan), vec!["plan_size_exceeded"]);
}

#[test]
fn malformed_plans_and_replies_are_typed_failures() {
    assert_eq!(
        codes(&json!({"schemaVersion": 2})),
        vec!["unsupported_plan_schema"]
    );
    assert_eq!(
        codes(&json!({"schemaVersion": 1, "nodes": "x"})),
        vec!["plan_malformed"]
    );
    assert_eq!(
        parse_planner_reply(b"not json").unwrap_err(),
        "invalid_planner_reply"
    );
    assert_eq!(
        parse_planner_reply(br#"{"protocolVersion":1,"plan":{},"extra":1}"#).unwrap_err(),
        "invalid_planner_reply"
    );
    let reply = parse_planner_reply(br#"{"protocolVersion":1,"plan":{"a":1}}"#).unwrap();
    assert!(
        reply.effective_model.is_none(),
        "absent model stays unknown"
    );
}
