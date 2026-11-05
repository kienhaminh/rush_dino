//! Real-model preparation of an idea against an approved Workflow catalog.

use std::{
    panic::AssertUnwindSafe,
    time::{Duration, Instant},
};

use futures::FutureExt;
use serde_json::{json, Value};

use crate::harness::{Eval, Outcome};

const MATCHING_SLOT: &str = "Eval preparation fixture: upgrade notes";
const UNRELATED_SLOT: &str = "Eval preparation fixture: invoice reconciliation";

async fn catalog(eval: &Eval) -> Result<Vec<Value>, String> {
    let (status, result) = eval
        .server
        .api
        .call(reqwest::Method::GET, "/api/processes", None)
        .await;
    if !status.is_success() {
        return Err(format!("could not list Workflows: {status} {result}"));
    }
    result["items"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("invalid Workflow catalog: {result}"))
}

async fn approved_workflow(eval: &Eval, name: &str, purpose: &str) -> Result<String, String> {
    let existing = catalog(eval)
        .await?
        .into_iter()
        .find(|item| item["name"] == name);
    let criteria = json!(["The requested deliverable is complete"]);
    let validator = json!({
        "source": "return {passed: false, summary: 'Pending review', criteria: input.criteria.map(criterion => ({criterion, passed: false, evidence: []}))};",
        "criteria": criteria
    });
    let body = json!({
        "expectedVersion": existing.as_ref().map_or(json!(0), |item| item["version"].clone()),
        "name": name,
        "purpose": purpose,
        "instructions": "Produce the requested deliverable and check it against the criteria.",
        "completionCriteria": criteria,
        "enabled": true,
        "maxNodes": 4,
        "mode": "fixed",
        "graph": {
            "schemaVersion": 4, "objective": purpose, "criteria": criteria,
            "maxConcurrency": 1, "edges": [], "validator": validator,
            "nodes": [{"id": "deliver", "capability": "script",
                "instructions": "Produce the requested deliverable.", "dependsOn": [],
                "inputs": [], "outputs": [], "timeoutSeconds": 60, "maxAttempts": 1,
                "script": {"source": "return {text: 'delivered'};"}, "validator": validator,
                "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": false},
                "outputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"], "additionalProperties": false}}]
        },
        "validator": validator
    });
    let (method, path) = match existing {
        Some(item) => (
            reqwest::Method::PUT,
            format!(
                "/api/processes/{}",
                item["id"].as_str().ok_or("Workflow has no id")?
            ),
        ),
        None => (reqwest::Method::POST, "/api/processes".to_owned()),
    };
    let (status, saved) = eval.server.api.call(method, &path, Some(body)).await;
    if !status.is_success() {
        return Err(format!("could not save Workflow: {status} {saved}"));
    }
    let id = saved["id"]
        .as_str()
        .ok_or("saved Workflow has no id")?
        .to_owned();
    let (status, approved) = eval
        .server
        .api
        .call(
            reqwest::Method::POST,
            &format!("/api/processes/{id}/approve"),
            Some(json!({"expectedVersion": saved["version"]})),
        )
        .await;
    if !status.is_success() {
        return Err(format!("could not approve Workflow: {status} {approved}"));
    }
    Ok(id)
}

async fn disable_fixtures(eval: &Eval) -> Result<(), String> {
    let mut errors = Vec::new();
    for fixture in catalog(eval).await?.into_iter().filter(|item| {
        [MATCHING_SLOT, UNRELATED_SLOT]
            .iter()
            .any(|name| item["name"] == *name)
            && item["enabled"] == true
    }) {
        let id = fixture["id"].as_str().unwrap_or_default();
        let body = json!({
            "expectedVersion": fixture["version"], "name": fixture["name"],
            "purpose": fixture["purpose"], "instructions": fixture["instructions"],
            "completionCriteria": fixture["completionCriteria"], "enabled": false,
            "maxNodes": fixture["maxNodes"], "mode": fixture["mode"],
            "validator": fixture["validator"]
        });
        let (status, result) = eval
            .server
            .api
            .call(
                reqwest::Method::PUT,
                &format!("/api/processes/{id}"),
                Some(body),
            )
            .await;
        if !status.is_success() {
            errors.push(format!("{id}: {status} {result}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// A matching approved Workflow is proposed, and no phase runs before approval.
pub async fn prepares_idea_with_matching_workflow(eval: &Eval, tag: &str) -> Outcome {
    let outcome = AssertUnwindSafe(run_preparation(eval, tag))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| Outcome::harness_failure("preparation scenario panicked".into()));
    match disable_fixtures(eval).await {
        Ok(()) => outcome,
        Err(error) => Outcome::harness_failure(format!(
            "could not disable Workflow fixtures: {error}; original outcome: {}",
            outcome.reason
        )),
    }
}

async fn run_preparation(eval: &Eval, tag: &str) -> Outcome {
    let (_, project) = eval
        .fixture_project(
            tag,
            &[(
                "CHANGELOG.md",
                "# 2.0\n- Configuration keys were renamed.\n",
            )],
        )
        .await;
    let product = format!("Project {tag}");
    let matching = approved_workflow(eval, MATCHING_SLOT,
        &format!("Write release notes for existing {product} users upgrading to a new version, highlighting breaking changes and migration steps.")).await;
    let matching = match matching {
        Ok(id) => id,
        Err(error) => return Outcome::harness_failure(error),
    };
    let unrelated = approved_workflow(
        eval,
        UNRELATED_SLOT,
        "Reconcile customer invoices against bank payments and report discrepancies.",
    )
    .await;
    let unrelated = match unrelated {
        Ok(id) => id,
        Err(error) => return Outcome::harness_failure(error),
    };
    let workflows_before = eval.workflow_ids().await;
    let created = eval.server.api.post("/api/tasks/ideas", json!({
        "commandId": format!("eval-{}", uuid::Uuid::new_v4()),
        "expectedVersion": 0,
        "projectId": project,
        "idea": format!("Write release notes for existing {product} users upgrading to version 2.0. Explain the breaking configuration changes and migration steps from CHANGELOG.md. The deliverable is a concise Markdown document.")
    })).await;
    let id = created["id"].as_str().expect("task id");
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut task;
    loop {
        task = eval.task(id).await;
        if task["preparation"]["state"] == "asking" {
            let questions = task["preparation"]["questions"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for question in questions.iter().filter(|q| q["state"] == "pending") {
                let (status, answered) = eval
                    .server
                    .api
                    .call(
                        reqwest::Method::POST,
                        &format!("/api/tasks/{id}/commands"),
                        Some(json!({
                            "commandId": format!("eval-{}", uuid::Uuid::new_v4()),
                            "expectedVersion": task["version"], "action": "answer",
                            "questionId": question["id"], "skip": true
                        })),
                    )
                    .await;
                if !status.is_success() {
                    return Outcome::harness_failure(format!(
                        "could not skip preparation question: {status} {answered}"
                    ));
                }
                task = answered;
            }
        }
        if task["preparation"]["state"] == "proposed" || Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let selected = task["preparation"]["proposal"]["processId"].as_str();
    let phases_empty = task["phases"].as_array().is_some_and(Vec::is_empty);
    let new_workflows: Vec<String> = eval
        .workflow_ids()
        .await
        .into_iter()
        .filter(|id| !workflows_before.contains(id))
        .collect();
    let passed = task["preparation"]["state"] == "proposed"
        && task["state"] == "needs_attention"
        && selected == Some(matching.as_str())
        && phases_empty
        && new_workflows.is_empty();
    Outcome::of(Vec::new(), passed, format!("task {task}; matching {matching}; unrelated {unrelated}; new workflows {new_workflows:?}"))
}
