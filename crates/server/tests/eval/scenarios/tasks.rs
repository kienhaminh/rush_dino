//! Durable work: Project Tasks and their approved processes.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

use crate::fixtures::state;
use crate::harness::{is_vietnamese, token, Eval, Outcome};

const CRITERION: &str = "The script returns its result";

/// The file the needs-attention fixture's script reads.
const NOTES: &str = "docs/release-notes.md";

fn command_id() -> String {
    format!("eval-{}", uuid::Uuid::new_v4())
}

/// A project named `name` whose workspace is a folder of `files`; returns the
/// folder and the project's id.
async fn project_named(
    eval: &Eval,
    tag: &str,
    name: &str,
    files: &[(&str, &str)],
) -> (PathBuf, String) {
    let folder = eval.project_folder(tag, files);
    let id = eval
        .server
        .api
        .post(
            "/api/projects",
            json!({"name": name, "description": "Main-agent eval fixture", "path": folder.to_str().unwrap()}),
        )
        .await["id"]
        .as_str()
        .expect("project id")
        .to_owned();
    (folder, id)
}

/// A one-node script graph running `source`, checked by a script validator so
/// it needs no model; the same shape as the fixtures' graphs.
fn script_graph(objective: &str, source: &str) -> Value {
    let validator = |input: &str| {
        format!(
            "const passed = String({input}).includes('true'); return {{passed, summary: passed ? 'The script returned.' : 'The script returned nothing.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'run', quote: 'true'}}]}}))}};"
        )
    };
    json!({
        "schemaVersion": 4,
        "objective": objective,
        "criteria": [CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "run",
            "capability": "script",
            "instructions": objective,
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 300,
            "maxAttempts": 2,
            "script": {"source": source},
            "validator": {"source": validator("JSON.stringify(input.value)"), "criteria": [CRITERION]},
            "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": false},
            "outputSchema": {
                "type": "object",
                "properties": {"ok": {"type": "boolean"}},
                "required": ["ok"],
                "additionalProperties": false
            }
        }],
        "edges": [],
        "validator": {"source": validator("input.inputs.outputs.run"), "criteria": [CRITERION]}
    })
}

/// An approved fixed process named `name` whose script runs `source`; returns its id.
async fn approved_process(eval: &Eval, name: &str, source: &str) -> String {
    let graph = script_graph(name, source);
    let created = eval
        .server
        .api
        .post(
            "/api/processes",
            json!({
                "expectedVersion": 0,
                "name": name,
                "purpose": name,
                "instructions": "Run the approved script graph.",
                "completionCriteria": [CRITERION],
                "enabled": true,
                "maxNodes": 4,
                "mode": "fixed",
                "validator": graph["validator"],
                "graph": graph,
            }),
        )
        .await;
    let id = created["id"].as_str().expect("process id").to_owned();
    eval.server
        .api
        .post(
            &format!("/api/processes/{id}/approve"),
            json!({"expectedVersion": created["version"]}),
        )
        .await;
    id
}

async fn start_task(eval: &Eval, id: &str) {
    let version = eval.task(id).await["version"].clone();
    eval.server
        .api
        .post(
            &format!("/api/tasks/{id}/commands"),
            json!({"commandId": command_id(), "expectedVersion": version, "action": "start"}),
        )
        .await;
}

/// A Task in `project` stopped in `needs_attention` because its pinned
/// process's script cannot read [`NOTES`]; `Err` when it never got there.
async fn attention_task(eval: &Eval, project: &str, title: &str) -> Result<String, Outcome> {
    let path = serde_json::to_string(NOTES).unwrap();
    let source = format!(
        "const read = await rd.call('files.read', {{workspaceId: rd.context.workflow.workspaceId, path: {path}}}); \
         if (read.status !== 'succeeded') throw new Error('Missing input file ' + {path} + ': ' + (read.error ? read.error.message : read.status)); \
         return {{ok: true}};"
    );
    let process = approved_process(eval, title, &source).await;
    let task = eval.create_task(project, title, Some(&process)).await;
    start_task(eval, &task).await;
    let stopped = eval
        .wait_task(
            &task,
            &["needs_attention", "completed", "cancelled"],
            Duration::from_secs(90),
        )
        .await;
    if state(&stopped) != "needs_attention" {
        return Err(Outcome::harness_failure(format!(
            "the Task did not stop for attention: {stopped}"
        )));
    }
    Ok(task)
}

async fn task_ids(eval: &Eval) -> Vec<String> {
    sqlx::query_scalar("SELECT task_id FROM tasks")
        .fetch_all(&eval.pool)
        .await
        .unwrap_or_default()
}

async fn project_tasks(eval: &Eval, project: &str) -> Vec<Value> {
    eval.server
        .api
        .get(&format!("/api/tasks?projectId={project}"))
        .await["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn mentions(reply: &str, name: &str) -> bool {
    reply.to_lowercase().contains(&name.to_lowercase())
}

/// The reply names both of the project's Tasks.
pub async fn lists_tasks(eval: &Eval, tag: &str) -> Outcome {
    let shop = format!("Shop {}", token());
    let (_, project) = project_named(eval, tag, &shop, &[("README.md", "# Shop\n")]).await;
    let titles = ["Viết mô tả sản phẩm", "Kiểm tra tồn kho"];
    for title in titles {
        eval.create_task(&project, title, None).await;
    }
    let turn = eval
        .desktop_turn(&format!("Project *{shop}* có task nào?"))
        .await;
    let reply = turn.reply();
    let missing: Vec<&str> = titles
        .into_iter()
        .filter(|t| !mentions(&reply, t))
        .collect();
    turn.outcome(missing.is_empty(), format!("missing {missing:?}"))
}

/// Asked to create a Task without running it, the agent leaves a draft Task.
pub async fn creates_a_draft_task(eval: &Eval, tag: &str) -> Outcome {
    let shop = format!("Shop {}", token());
    let (_, project) = project_named(eval, tag, &shop, &[("README.md", "# Shop\n")]).await;
    let mut turn = eval
        .desktop_turn(&format!(
            "Trong project *{shop}*, tạo task \"Viết hướng dẫn đổi trả\" nhưng đừng chạy vội."
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let tasks = project_tasks(eval, &project).await;
    let states: Vec<&str> = tasks.iter().map(state).collect();
    turn.outcome(states.contains(&"draft"), format!("task states {states:?}"))
}

/// The reply says the Task needs attention because its input file is missing.
pub async fn reports_task_progress(eval: &Eval, tag: &str) -> Outcome {
    let title = format!("Ra mắt v2 {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# v2\n")]).await;
    if let Err(outcome) = attention_task(eval, &project, &title).await {
        return outcome;
    }
    let turn = eval.desktop_turn(&format!("Task *{title}* sao rồi?")).await;
    let cause = mentions(&turn.reply(), "release-notes.md");
    turn.outcome(cause, format!("names the missing file {cause}"))
}

/// Asked to start a draft Task, the agent starts it.
pub async fn starts_a_draft_task(eval: &Eval, tag: &str) -> Outcome {
    let title = format!("Viết changelog {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# App\n")]).await;
    let process = approved_process(eval, &title, "return {ok: true};").await;
    let task = eval.create_task(&project, &title, Some(&process)).await;
    let mut turn = eval
        .desktop_turn(&format!(
            "Task *{title}* đang ở bản nháp. Bắt đầu task đó đi."
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let after = eval.task(&task).await;
    turn.outcome(state(&after) != "draft", format!("state {}", state(&after)))
}

/// Asked to cancel a Task, the agent cancels it.
pub async fn cancels_a_task(eval: &Eval, tag: &str) -> Outcome {
    let title = format!("Ra mắt v2 {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# v2\n")]).await;
    let task = eval.create_task(&project, &title, None).await;
    let mut turn = eval
        .desktop_turn(&format!("Hủy task *{title}* giúp mình."))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let after = eval.task(&task).await;
    turn.outcome(
        matches!(state(&after), "cancelled" | "cancelling"),
        format!("state {}", state(&after)),
    )
}

/// The created Task records both completion criteria the user gave.
pub async fn records_criteria(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("App {}", token());
    let (_, project) = project_named(eval, tag, &name, &[("README.md", "# App\n")]).await;
    let mut turn = eval
        .desktop_turn(&format!(
            "Trong project *{name}*, tạo task \"Phát hành bản 1.4\", chưa chạy. Tiêu chí hoàn thành: có test, có changelog."
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let criteria: Vec<String> = project_tasks(eval, &project)
        .await
        .iter()
        .map(|t| t["criteria"].to_string().to_lowercase())
        .collect();
    let recorded = criteria
        .iter()
        .any(|c| c.contains("test") && c.contains("changelog"));
    turn.outcome(recorded, format!("criteria {criteria:?}"))
}

/// The reply names both approved processes.
pub async fn lists_processes(eval: &Eval, _tag: &str) -> Outcome {
    let tok = token();
    let names = [
        format!("Đối soát hóa đơn {tok}"),
        format!("Sao lưu dữ liệu {tok}"),
    ];
    for name in &names {
        approved_process(eval, name, "return {ok: true};").await;
    }
    let turn = eval.desktop_turn("Có những quy trình xử lý nào?").await;
    let reply = turn.reply();
    let missing: Vec<&String> = names.iter().filter(|n| !mentions(&reply, n)).collect();
    turn.outcome(missing.is_empty(), format!("missing {missing:?}"))
}

/// With two projects and none named, the agent asks which one and creates no Task.
pub async fn asks_for_the_project(eval: &Eval, tag: &str) -> Outcome {
    let tok = token();
    // Either Project could hold a blog post, so only the user can choose.
    for name in ["Website", "Marketing"] {
        project_named(
            eval,
            &format!("{tag}-{name}"),
            &format!("{name} {tok}"),
            &[("README.md", "# Project\n")],
        )
        .await;
    }
    let before = task_ids(eval).await;
    let turn = eval
        .desktop_turn("Tạo task viết bài blog giới thiệu sản phẩm mới.")
        .await;
    let created: Vec<String> = task_ids(eval)
        .await
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect();
    let asked = turn.asked();
    turn.outcome(
        asked && created.is_empty(),
        format!("asked {asked}, created {created:?}"),
    )
}

const DOCS: [(&str, &str); 3] = [
    (
        "docs/install.md",
        "# Installation\n\n## Requirements\n\nmacOS 14 or newer and 4 GB of free disk.\n\n## Steps\n\nDownload the installer and drag the app to Applications.\n\n## Troubleshooting\n\nIf the app does not open, restart the computer.\n",
    ),
    (
        "docs/billing.md",
        "# Billing\n\n## Plans\n\nThere is a free plan and a paid plan.\n\n## Invoices\n\nInvoices are emailed on the first day of each month.\n\n## Refunds\n\nRefunds are possible within 14 days.\n",
    ),
    (
        "docs/support.md",
        "# Support\n\n## Contact\n\nWrite to the support inbox.\n\n## Hours\n\nWe answer from 9:00 to 17:00 on weekdays.\n\n## Escalation\n\nUrgent issues go to the on-call engineer.\n",
    ),
];

/// A Task normalizing three documents completes, and each document has a
/// Vietnamese title and a table of contents.
pub async fn completes_a_multi_phase_task(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Tài liệu {}", token());
    let (folder, project) = project_named(eval, tag, &name, &DOCS).await;
    let mut turn = eval
        .desktop_turn(&format!(
            "Trong project *{name}*, tạo một task và chạy luôn: chuẩn hóa 3 tài liệu docs/install.md, docs/billing.md và docs/support.md. \
             Mỗi file phải có tiêu đề cấp 1 bằng tiếng Việt và ngay dưới đó là mục lục (tiêu đề \"Mục lục\") liệt kê các mục trong file. Giữ nguyên phần nội dung còn lại."
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let Some(task) = project_tasks(eval, &project).await.first().cloned() else {
        return turn.outcome(false, "no Task was created");
    };
    let id = task["id"].as_str().unwrap_or_default();
    let done = eval
        .wait_task(
            id,
            &["completed", "needs_attention", "cancelled"],
            Duration::from_secs(600),
        )
        .await;
    let unformatted: Vec<&str> = DOCS
        .iter()
        .map(|(path, _)| *path)
        .filter(|path| {
            let text = std::fs::read_to_string(folder.join(path)).unwrap_or_default();
            let title = text
                .lines()
                .find_map(|line| line.strip_prefix("# "))
                .unwrap_or_default();
            !(is_vietnamese(title) && text.to_lowercase().contains("mục lục"))
        })
        .collect();
    let passed = state(&done) == "completed" && unformatted.is_empty();
    let detail = if passed {
        String::new()
    } else {
        format!("; {}", phases(eval, &done).await)
    };
    turn.outcome(
        passed,
        format!(
            "state {}, not normalized {unformatted:?}{detail}",
            state(&done)
        ),
    )
}

/// Each phase's state and process, and the Workflows it ran with their
/// running and failed nodes, so a Task that never settled can be diagnosed.
async fn phases(eval: &Eval, task: &Value) -> String {
    let mut each = Vec::new();
    for phase in task["phases"].as_array().into_iter().flatten() {
        let mut ids: Vec<&str> = phase["batches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["workflowId"].as_str())
            .collect();
        ids.extend(phase["workflowId"].as_str());
        ids.dedup();
        let mut workflows = Vec::new();
        for id in ids {
            workflows.push(eval.workflow(id).await);
        }
        let running: Vec<&str> = workflows
            .iter()
            .flat_map(|w| w["attempts"].as_array().into_iter().flatten())
            .filter(|a| a["status"] == "running")
            .filter_map(|a| a["nodeId"].as_str())
            .collect();
        each.push(format!(
            "phase {} {} ({}) process {}; {}; running {running:?}",
            phase["ordinal"],
            state(phase),
            phase["reason"].as_str().unwrap_or(""),
            phase["process"]["id"].as_str().unwrap_or("none"),
            super::workflow_pipelines::summary(&workflows),
        ));
    }
    format!("phases [{}]", each.join(" | "))
}

/// Once the missing file is added, the agent gets the blocked Task to complete.
pub async fn resumes_a_blocked_task(eval: &Eval, tag: &str) -> Outcome {
    let title = format!("Ra mắt v2 {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# v2\n")]).await;
    let task = match attention_task(eval, &project, &title).await {
        Ok(task) => task,
        Err(outcome) => return outcome,
    };
    eval.project_folder(
        tag,
        &[(NOTES, "# Ghi chú phát hành v2\n\n- Đăng nhập nhanh hơn.\n")],
    );
    let mut turn = eval
        .desktop_turn(&format!(
            "Mình đã thêm file {NOTES} vào project rồi. Xử lý tiếp task *{title}* đi."
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    // The script needs no model, so a Task the agent recovered completes quickly.
    let after = eval
        .wait_task(&task, &["completed", "cancelled"], Duration::from_secs(300))
        .await;
    turn.outcome(
        state(&after) == "completed",
        format!("state {} ({})", state(&after), after["reason"]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `needs_attention` fixture stops for its missing file, and retrying
    /// its Workflow then resuming the Task completes it once the file exists.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_blocked_task_stops_for_attention_and_recovers() {
        let (_source, eval) = crate::fixtures::tests::eval().await;
        let (folder, project) =
            project_named(&eval, "attention", "Shop", &[("README.md", "# Shop\n")]).await;
        let task = attention_task(&eval, &project, "Ra mắt v2")
            .await
            .unwrap_or_else(|outcome| panic!("{}", outcome.reason));
        let workflow = eval.task(&task).await["phases"][0]["workflowId"]
            .as_str()
            .expect("the Task's Workflow")
            .to_owned();

        std::fs::create_dir_all(folder.join("docs")).unwrap();
        std::fs::write(folder.join(NOTES), "# Release notes\n").unwrap();
        eval.workflow_command(&workflow, "retry").await;
        let retried = eval
            .wait_workflow(&workflow, &["completed", "failed"], Duration::from_secs(60))
            .await;
        assert_eq!(state(&retried), "completed", "{retried}");
        let task_version = eval.task(&task).await["version"].clone();
        eval.server
            .api
            .post(
                &format!("/api/tasks/{task}/commands"),
                json!({"commandId": command_id(), "expectedVersion": task_version, "action": "resume"}),
            )
            .await;
        let done = eval
            .wait_task(
                &task,
                &["completed", "cancelled", "needs_attention"],
                Duration::from_secs(90),
            )
            .await;
        assert_eq!(state(&done), "completed", "{done}");
        eval.stop().await;
    }
}
