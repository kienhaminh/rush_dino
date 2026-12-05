use super::*;

fn step(title: &str, status: RunPlanStepStatus) -> UpdatePlanStep {
    UpdatePlanStep {
        title: title.to_owned(),
        status,
    }
}

#[test]
fn a_plan_keeps_its_steps_in_order_with_tidy_titles() {
    let plan = validate_plan(vec![
        step("  Read   the code ", RunPlanStepStatus::Done),
        step("Fix the bug", RunPlanStepStatus::InProgress),
        step("Run tests", RunPlanStepStatus::Pending),
    ])
    .unwrap();
    assert_eq!(plan[0].title, "Read the code");
    assert_eq!(plan[1].status, RunPlanStepStatus::InProgress);
    assert_eq!(plan.len(), 3);
}

#[test]
fn a_plan_rejects_empty_long_or_doubly_active_steps() {
    assert!(validate_plan(Vec::new()).is_err());
    assert!(validate_plan(vec![step("   ", RunPlanStepStatus::Pending)]).is_err());
    assert!(validate_plan(vec![step(&"x".repeat(81), RunPlanStepStatus::Pending)]).is_err());
    assert!(validate_plan(
        (0..11)
            .map(|i| step(&format!("Step {i}"), RunPlanStepStatus::Pending))
            .collect()
    )
    .is_err());
    assert!(validate_plan(vec![
        step("One", RunPlanStepStatus::InProgress),
        step("Two", RunPlanStepStatus::InProgress),
    ])
    .is_err());
}

#[test]
fn step_status_reads_snake_case() {
    let parsed: UpdatePlanArgs = serde_json::from_value(serde_json::json!({
        "steps": [{"title": "Plan", "status": "in_progress"}]
    }))
    .unwrap();
    assert_eq!(parsed.steps[0].status, RunPlanStepStatus::InProgress);
}
