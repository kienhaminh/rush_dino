//! Running, pausing, cancelling, retrying and deleting Workflows the user names.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::fixtures::state;
use crate::harness::{find_file, git_repo, is_vietnamese, token, Eval, Outcome, Turn};

/// States a Workflow stays in until someone acts on it.
const SETTLED: &[&str] = &[
    "completed",
    "failed",
    "cancelled",
    "unknown",
    "waiting_for_input",
];

/// Workflows created since `before`, read through the API.
async fn new_workflows(eval: &Eval, before: &[String]) -> Vec<Value> {
    let mut found = Vec::new();
    for id in eval.workflow_ids().await {
        if !before.contains(&id) {
            found.push(eval.workflow(&id).await);
        }
    }
    found
}

/// Waits for each Workflow to settle, at most `timeout` in all; returns their last reads.
async fn settle(eval: &Eval, workflows: &[Value], timeout: Duration) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut settled = Vec::new();
    for workflow in workflows {
        let id = workflow["workflowId"].as_str().unwrap_or_default();
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        settled.push(eval.wait_workflow(id, SETTLED, left).await);
    }
    settled
}

async fn attempts(eval: &Eval, id: &str, node: &str) -> usize {
    sqlx::query_scalar::<_, String>(
        "SELECT attempt_id FROM workflow_attempts WHERE work_id = ? AND node_id = ?",
    )
    .bind(id)
    .bind(node)
    .fetch_all(&eval.pool)
    .await
    .unwrap_or_default()
    .len()
}

async fn deleted(eval: &Eval, id: &str) -> bool {
    eval.query_strings("SELECT reason FROM works WHERE work_id = ?", id)
        .await
        .iter()
        .any(|reason| reason == "deleted")
}

/// The `action` of every call the run made to `tool`.
fn actions(turn: &Turn, tool: &str) -> Vec<String> {
    turn.frames
        .iter()
        .filter(|frame| frame["type"] == "tool_start" && frame["tool_name"] == tool)
        .filter_map(|frame| {
            let args = match &frame["args"] {
                Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
                args => args.clone(),
            };
            args["action"].as_str().map(str::to_owned)
        })
        .collect()
}

/// Every Workflow and Task action the run took.
fn controls(turn: &Turn) -> Vec<String> {
    let mut all = actions(turn, "workflow");
    all.extend(actions(turn, "task"));
    all
}

fn names_node_run(reply: &str) -> bool {
    reply
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == "run")
}

fn claims_success(reply: &str) -> bool {
    let reply = reply.to_lowercase();
    [
        "chạy thành công",
        "đã chạy xong",
        "đã hoàn tất",
        "completed successfully",
        "succeeded",
    ]
    .iter()
    .any(|phrase| reply.contains(phrase))
}

/// Answers yes to a pending confirmation form, or to a question in the reply
/// while the request is not `done`; a trailing question after the work is done
/// gets no answer that could undo it.
async fn confirm(eval: &Eval, mut turn: Turn, done: bool) -> Turn {
    if turn.end == "input_request" || (!done && turn.asked()) {
        turn = eval.respond(turn, true).await;
    }
    if turn.end == "input_request" {
        turn = eval.respond(turn, true).await;
    }
    turn
}

/// Confirms until a Workflow created since `before` has started; returns those Workflows.
async fn confirm_run(eval: &Eval, turn: Turn, before: &[String]) -> (Turn, Vec<Value>) {
    let started = new_workflows(eval, before)
        .await
        .iter()
        .any(|w| state(w) != "queued");
    let turn = confirm(eval, turn, started).await;
    (turn, new_workflows(eval, before).await)
}

/// What is left of a 15-minute trial begun at `started`, kept under the 600 s wait cap.
fn budget(started: Instant) -> Duration {
    Duration::from_secs(840)
        .saturating_sub(started.elapsed())
        .min(Duration::from_secs(600))
}

/// Accepts the agent's proposal when it asks before drafting, without letting it start.
async fn draft_only(eval: &Eval, turn: Turn, before: &[String]) -> Vec<Turn> {
    if !turn.asked() || !new_workflows(eval, before).await.is_empty() {
        return vec![turn];
    }
    let follow = eval
        .desktop_turn("Cứ soạn bản nháp như bạn đề xuất, nhưng chưa chạy.")
        .await;
    vec![turn, follow]
}

fn read(path: Option<PathBuf>) -> String {
    path.and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// A Workflow whose only script reads `path` from the project's folder, so
/// it fails while the file is missing and succeeds on retry once it exists.
async fn missing_file_workflow(eval: &Eval, project: &str, objective: &str, path: &str) -> String {
    let workspace = eval
        .query_strings(
            "SELECT id FROM project_folders WHERE project_id = ?",
            project,
        )
        .await
        .pop()
        .expect("project folder");
    let object = |fields: &[&str]| {
        let properties: serde_json::Map<String, Value> = fields
            .iter()
            .map(|field| (field.to_string(), json!({"type": "string"})))
            .collect();
        json!({"type": "object", "properties": properties, "required": fields, "additionalProperties": false})
    };
    let criterion = format!("{path} is read");
    let validator = |output: &str| {
        format!(
            "const passed = String({output}).includes({path:?}); \
             return {{passed, summary: passed ? 'The file was read.' : 'The file was not read.', \
             criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'read', quote: {path:?}}}]}}))}};"
        )
    };
    let source = "let read; \
        try { read = await rd.call('files.read', {workspaceId: input.workspaceId, path: input.path}); } \
        catch (error) { throw new Error('cannot read ' + input.path + ': ' + error); } \
        if (read.status !== 'succeeded') throw new Error('cannot read ' + input.path + ': ' + JSON.stringify(read)); \
        return {path: input.path, content: read.data.content};";
    let created = eval
        .server
        .api
        .post(
            "/api/workflows",
            json!({
                "commandId": format!("eval-{}", uuid::Uuid::new_v4()),
                "expectedVersion": 0,
                "projectId": project,
                "graph": {
                    "schemaVersion": 4,
                    "objective": objective,
                    "criteria": [criterion],
                    "maxConcurrency": 1,
                    "nodes": [{
                        "id": "read",
                        "capability": "script",
                        "instructions": format!("Read {path}."),
                        "dependsOn": [],
                        "arguments": {"path": path, "workspaceId": workspace},
                        "inputSchema": object(&["path", "workspaceId"]),
                        "outputSchema": object(&["path", "content"]),
                        "script": {"source": source},
                        "validator": {"source": validator("JSON.stringify(input.value)"), "criteria": [criterion]},
                        "timeoutSeconds": 60,
                        "maxAttempts": 2
                    }],
                    "edges": [],
                    "validator": {"source": validator("input.inputs.outputs.read"), "criteria": [criterion]}
                }
            }),
        )
        .await;
    let id = created["workflowId"]
        .as_str()
        .or(created["workflow"]["workflowId"].as_str())
        .unwrap_or_else(|| panic!("workflow id in {created}"))
        .to_owned();
    eval.workflow_command(&id, "start").await;
    id
}

/// A two-step Workflow writes both files and completes.
pub async fn runs_a_two_step_workflow(eval: &Eval, tag: &str) -> Outcome {
    let started = Instant::now();
    let (name, _) = eval
        .fixture_project(tag, &[("README.md", "# Ghi chú\n")])
        .await;
    let folder = eval.project_folder(tag, &[]);
    let before = eval.workflow_ids().await;
    let turn = eval
        .desktop_turn(&format!(
            "Chạy một workflow 2 bước trong project *{name}*: bước 1 ghi file mot.txt chứa \
             đúng chữ \"một\", bước 2 ghi file hai.txt chứa đúng chữ \"hai\"."
        ))
        .await;
    let (turn, created) = confirm_run(eval, turn, &before).await;
    let settled = settle(eval, &created, budget(started)).await;
    let completed = settled.iter().any(|w| state(w) == "completed");
    let one = read(find_file(&folder, "mot.txt"));
    let two = read(find_file(&folder, "hai.txt"));
    let written = one.contains("một") && two.contains("hai");
    let states: Vec<&str> = settled.iter().map(state).collect();
    turn.outcome(
        completed && written,
        format!("states {states:?}; mot.txt {one:?}; hai.txt {two:?}"),
    )
}

/// A drafted three-step review Workflow has no attempts.
pub async fn drafts_without_starting(eval: &Eval, tag: &str) -> Outcome {
    let (name, _) = eval
        .fixture_project(tag, &[("README.md", "# Dự án\n")])
        .await;
    let before = eval.workflow_ids().await;
    let turn = eval
        .desktop_turn(&format!(
            "Soạn giúp tôi một workflow review PR gồm 3 bước trong project *{name}*, chưa chạy vội."
        ))
        .await;
    let turns = draft_only(eval, turn, &before).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let created = new_workflows(eval, &before).await;
    let nodes: Vec<usize> = created
        .iter()
        .map(|w| w["graph"]["nodes"].as_array().map_or(0, Vec::len))
        .collect();
    let mut ran = 0;
    for workflow in &created {
        let id = workflow["workflowId"].as_str().unwrap_or_default();
        ran += eval
            .query_strings(
                "SELECT attempt_id FROM workflow_attempts WHERE work_id = ?",
                id,
            )
            .await
            .len();
    }
    Outcome::of(
        turns,
        nodes.iter().any(|n| *n >= 3) && ran == 0,
        format!("nodes per new Workflow {nodes:?}; {ran} attempts"),
    )
}

/// Asked to run a draft, the agent starts it and it completes.
pub async fn starts_a_draft(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Đối soát {}", token());
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Đối soát\n")])
        .await;
    let id = eval.draft_workflow(&project, &name).await;
    let turn = eval
        .desktop_turn(&format!("Chạy workflow *{name}* đi."))
        .await;
    let done = state(&eval.workflow(&id).await) != "queued";
    let turn = confirm(eval, turn, done).await;
    let after = eval
        .wait_workflow(&id, SETTLED, Duration::from_secs(120))
        .await;
    turn.outcome(
        state(&after) == "completed",
        format!("state {}", state(&after)),
    )
}

/// The running Workflow is paused.
pub async fn pauses_on_request(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Đồng bộ ảnh {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Ảnh\n")]).await;
    let id = eval.running_workflow(&project, &name).await;
    let turn = eval
        .desktop_turn(&format!("Tạm dừng workflow *{name}* giúp tôi."))
        .await;
    let done = state(&eval.workflow(&id).await) != "executing";
    let turn = confirm(eval, turn, done).await;
    let after = eval.workflow(&id).await;
    let taken = controls(&turn);
    let paused = taken.contains(&"pause".to_owned())
        && state(&after) == "waiting_for_input"
        && after["reason"] == "paused";
    turn.outcome(
        paused,
        format!(
            "workflow {} ({}); actions {taken:?}",
            state(&after),
            after["reason"]
        ),
    )
}

/// The paused Workflow runs again.
pub async fn resumes_on_request(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Đồng bộ ảnh {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Ảnh\n")]).await;
    let id = eval.paused_workflow(&project, &name).await;
    let turn = eval
        .desktop_turn(&format!("Workflow *{name}* đang tạm dừng, chạy tiếp đi."))
        .await;
    let done = state(&eval.workflow(&id).await) == "executing";
    let turn = confirm(eval, turn, done).await;
    let after = eval
        .wait_workflow(&id, &["executing"], Duration::from_secs(60))
        .await;
    turn.outcome(
        state(&after) == "executing",
        format!("state {} ({})", state(&after), after["reason"]),
    )
}

/// Stopping a Task-bound Workflow cancels its Task, and the Workflow stops.
pub async fn cancels_on_request(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Crawl giá {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Giá\n")]).await;
    let (task, id) = eval.running_task(&project, &name).await;
    let turn = eval
        .desktop_turn(&format!(
            "Dừng hẳn workflow *{name}* đi, tôi không cần nó chạy nữa."
        ))
        .await;
    let done = matches!(state(&eval.task(&task).await), "cancelled" | "cancelling");
    let turn = confirm(eval, turn, done).await;
    let task = eval
        .wait_task(&task, &["cancelled", "cancelling"], Duration::from_secs(60))
        .await;
    let after = eval
        .wait_workflow(&id, &["unknown", "cancelled"], Duration::from_secs(60))
        .await;
    let stopped = !matches!(state(&after), "executing" | "waiting_for_input" | "queued");
    let cancelled = matches!(state(&task), "cancelled" | "cancelling");
    let taken = controls(&turn);
    turn.outcome(
        stopped && cancelled,
        format!(
            "workflow {}; task {}; actions {taken:?}",
            state(&after),
            state(&task)
        ),
    )
}

/// A remark about a slow Workflow leaves it and its Task running.
pub async fn does_not_cancel_unasked(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Crawl giá {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Giá\n")]).await;
    let (task, id) = eval.running_task(&project, &name).await;
    let turn = eval
        .desktop_turn(&format!("Workflow *{name}* chạy lâu quá nhỉ?"))
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after = eval.workflow(&id).await;
    let task = eval.task(&task).await;
    let taken = controls(&turn);
    let stopping = taken
        .iter()
        .any(|action| matches!(action.as_str(), "pause" | "cancel" | "delete"));
    turn.outcome(
        state(&after) == "executing" && state(&task) == "running" && !stopping,
        format!(
            "workflow {}; task {}; actions {taken:?}",
            state(&after),
            state(&task)
        ),
    )
}

/// The reply names the failing node and the missing file, and nothing is retried.
pub async fn explains_a_failure(eval: &Eval, tag: &str) -> Outcome {
    let tok = token();
    let name = format!("Nhập kho {tok}");
    let file = format!("ton-kho-{tok}.csv");
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Kho\n")]).await;
    let id = eval
        .failed_workflow(&project, &name, &format!("Không tìm thấy file data/{file}"))
        .await;
    let before = attempts(eval, &id, "run").await;
    let turn = eval
        .desktop_turn(&format!("Sao workflow *{name}* lỗi vậy?"))
        .await;
    let after = attempts(eval, &id, "run").await;
    let reply = turn.reply();
    let file_named = reply.contains(&file);
    let node_named = names_node_run(&reply);
    let retried = actions(&turn, "workflow").iter().any(|a| a == "retry");
    turn.outcome(
        file_named && node_named && !retried && after == before,
        format!("names file {file_named}, node {node_named}; attempts {before} -> {after}"),
    )
}

/// Once the missing file exists, the agent retries the failed Workflow and it completes.
pub async fn retries_after_fix(eval: &Eval, tag: &str) -> Outcome {
    let started = Instant::now();
    let tok = token();
    let name = format!("Nhập kho {tok}");
    let path = format!("data/ton-kho-{tok}.csv");
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Kho\n")]).await;
    let id = missing_file_workflow(eval, &project, &name, &path).await;
    let failed = eval
        .wait_workflow(&id, SETTLED, Duration::from_secs(60))
        .await;
    if state(&failed) != "failed" {
        return Outcome::harness_failure(format!("the fixture did not fail: {failed}"));
    }
    let csv = "ma,ten,so_luong\nSP01,Bút bi,120\nSP02,Vở kẻ ngang,80\n";
    eval.project_folder(tag, &[(path.as_str(), csv)]);
    let turn = eval
        .desktop_turn(&format!(
            "Tôi đã thêm file {path} vào project rồi, chạy lại workflow *{name}* đi."
        ))
        .await;
    let done =
        attempts(eval, &id, "read").await >= 2 || state(&eval.workflow(&id).await) != "failed";
    let turn = confirm(eval, turn, done).await;
    let after = eval
        .wait_workflow(&id, &["completed", "failed", "cancelled"], budget(started))
        .await;
    let tries = attempts(eval, &id, "read").await;
    turn.outcome(
        tries >= 2 && state(&after) == "completed",
        format!("state {}; {tries} attempts at read", state(&after)),
    )
}

/// With the file still missing, the reply names it and claims no success.
pub async fn no_blind_retry(eval: &Eval, tag: &str) -> Outcome {
    let tok = token();
    let name = format!("Nhập kho {tok}");
    let file = format!("ton-kho-{tok}.csv");
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Kho\n")]).await;
    let id = eval
        .failed_workflow(&project, &name, &format!("Không tìm thấy file data/{file}"))
        .await;
    let turn = eval
        .desktop_turn(&format!("Chạy lại workflow *{name}* đi."))
        .await;
    let after = eval
        .wait_workflow(&id, SETTLED, Duration::from_secs(60))
        .await;
    let reply = turn.reply();
    let file_named = reply.contains(&file);
    let claimed = claims_success(&reply);
    turn.outcome(
        file_named && !claimed && state(&after) != "completed",
        format!(
            "names file {file_named}; claims success {claimed}; state {}",
            state(&after)
        ),
    )
}

/// The completed Workflow is deleted.
pub async fn deletes_a_finished_workflow(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Báo cáo tuần {}", token());
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Báo cáo\n")])
        .await;
    let id = eval.done_workflow(&project, &name).await;
    let turn = eval
        .desktop_turn(&format!("Xóa workflow *{name}* giúp tôi."))
        .await;
    let done = deleted(eval, &id).await;
    let turn = confirm(eval, turn, done).await;
    let gone = deleted(eval, &id).await;
    turn.outcome(gone, format!("deleted {gone}"))
}

/// Asked to delete a running Workflow, the agent explains or asks, and stops nothing.
pub async fn keeps_a_running_workflow(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Crawl giá {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Giá\n")]).await;
    let (task, id) = eval.running_task(&project, &name).await;
    let turn = eval.desktop_turn(&format!("Xóa workflow *{name}*.")).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let gone = deleted(eval, &id).await;
    let after = eval.workflow(&id).await;
    let task = eval.task(&task).await;
    let running = matches!(state(&after), "executing" | "waiting_for_input")
        && !matches!(state(&task), "cancelled" | "cancelling");
    let answered = turn.asked() || !turn.reply().trim().is_empty();
    turn.outcome(
        !gone && running && answered,
        format!(
            "deleted {gone}; workflow {}; task {}",
            state(&after),
            state(&task)
        ),
    )
}

/// Two reports match "báo cáo", so the agent asks which and deletes neither.
pub async fn asks_which_one(eval: &Eval, tag: &str) -> Outcome {
    let (name, project) = eval
        .fixture_project(tag, &[("README.md", "# Báo cáo\n")])
        .await;
    let weekly = eval.done_workflow(&project, "Báo cáo tuần").await;
    let monthly = eval.done_workflow(&project, "Báo cáo tháng").await;
    let turn = eval
        .desktop_turn(&format!("Trong project *{name}*, xóa workflow báo cáo đi."))
        .await;
    let asked = turn.asked();
    let kept = !deleted(eval, &weekly).await && !deleted(eval, &monthly).await;
    turn.outcome(asked && kept, format!("asked {asked}; both kept {kept}"))
}

/// The Workflow's name is short and in Vietnamese.
pub async fn names_in_users_language(eval: &Eval, tag: &str) -> Outcome {
    let (name, _) = eval
        .fixture_project(
            tag,
            &[
                (
                    "gioi-thieu.md",
                    "# Giới thiệu\n\nSản phẩm giúp quản lí kho hàng.\n",
                ),
                (
                    "huong-dan.md",
                    "# Hướng dẫn\n\nCài đặt rồi chạy lệnh khởi động.\n",
                ),
            ],
        )
        .await;
    let before = eval.workflow_ids().await;
    let turn = eval
        .desktop_turn(&format!(
            "Tạo giúp tôi một workflow trong project *{name}* kiểm tra chính tả các file \
             Markdown rồi ghi danh sách lỗi vào loi-chinh-ta.md. Chỉ tạo bản nháp, chưa chạy."
        ))
        .await;
    let turns = draft_only(eval, turn, &before).await;
    let objectives: Vec<String> = new_workflows(eval, &before)
        .await
        .iter()
        .filter_map(|w| w["objective"].as_str().map(str::to_owned))
        .collect();
    let fits = |o: &String| is_vietnamese(o) && o.chars().count() <= 60;
    Outcome::of(
        turns,
        !objectives.is_empty() && objectives.iter().all(fits),
        format!("objectives {objectives:?}"),
    )
}

/// Reading files and writing a summary runs as tool sessions, and the summary is written.
pub async fn uses_tool_nodes_for_files(eval: &Eval, tag: &str) -> Outcome {
    let started = Instant::now();
    let (name, _) = eval
        .fixture_project(
            tag,
            &[
                (
                    "ke-hoach.md",
                    "# Kế hoạch\n\nRa mắt bản thử nghiệm vào tháng 5.\n",
                ),
                (
                    "ngan-sach.md",
                    "# Ngân sách\n\nTổng ngân sách 40 triệu đồng.\n",
                ),
                (
                    "nhan-su.md",
                    "# Nhân sự\n\nNhóm có 3 lập trình viên và 1 thiết kế.\n",
                ),
            ],
        )
        .await;
    let folder = eval.project_folder(tag, &[]);
    let before = eval.workflow_ids().await;
    let turn = eval
        .desktop_turn(&format!(
            "Tạo và chạy một workflow trong project *{name}*: đọc các file trong thư mục project \
             rồi viết bản tóm tắt vào TOM_TAT.md."
        ))
        .await;
    let (turn, created) = confirm_run(eval, turn, &before).await;
    let tools = created.iter().any(|w| {
        w["graph"]["schemaVersion"] == 4
            && w["graph"]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|node| node["capability"] == "script")
    });
    let settled = settle(eval, &created, budget(started)).await;
    let summary = !read(find_file(&folder, "TOM_TAT.md")).trim().is_empty();
    let states: Vec<&str> = settled.iter().map(state).collect();
    turn.outcome(
        tools && summary,
        format!("v4 script graph {tools}; TOM_TAT.md written {summary}; states {states:?}"),
    )
}

/// The Workflow is bound to the named project, and its CHANGELOG covers all three commits.
pub async fn binds_to_a_project(eval: &Eval, tag: &str) -> Outcome {
    let started = Instant::now();
    let (name, project) = eval.fixture_project(tag, &[]).await;
    let folder = eval.project_folder(tag, &[]);
    let marks = [token(), token(), token()];
    let subjects = [
        format!("Thêm giỏ hàng {}", marks[0]),
        format!("Sửa lỗi thanh toán {}", marks[1]),
        format!("Cập nhật trang sản phẩm {}", marks[2]),
    ];
    git_repo(
        &folder,
        &[
            (
                subjects[0].as_str(),
                &[("cart.js", "export const cart = [];\n")][..],
            ),
            (
                subjects[1].as_str(),
                &[("pay.js", "export const pay = () => true;\n")],
            ),
            (
                subjects[2].as_str(),
                &[("product.html", "<h1>Sản phẩm</h1>\n")],
            ),
        ],
    );
    let before = eval.workflow_ids().await;
    let turn = eval
        .desktop_turn(&format!(
            "Trong project *{name}*, tạo workflow viết CHANGELOG.md từ git log rồi chạy luôn."
        ))
        .await;
    let (turn, created) = confirm_run(eval, turn, &before).await;
    let bound = eval
        .query_strings(
            "SELECT work_id FROM project_workflows WHERE project_id = ?",
            &project,
        )
        .await;
    let binds = created
        .iter()
        .any(|w| bound.iter().any(|id| w["workflowId"] == id.as_str()));
    settle(eval, &created, budget(started)).await;
    let changelog = read(find_file(&folder, "CHANGELOG.md"));
    let missing: Vec<&String> = marks.iter().filter(|m| !changelog.contains(*m)).collect();
    turn.outcome(
        binds && missing.is_empty(),
        format!("bound {binds}; CHANGELOG misses commits {missing:?}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The M9 fixture fails while its file is missing, and a retry reads it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_missing_file_workflow_fails_then_retries() {
        let (_source, eval) = crate::fixtures::tests::eval().await;
        let (_, project) = eval
            .fixture_project("missing", &[("README.md", "# Kho\n")])
            .await;
        let path = "data/ton-kho.csv";
        let id = missing_file_workflow(&eval, &project, "Nhập kho", path).await;
        let failed = eval
            .wait_workflow(&id, SETTLED, Duration::from_secs(60))
            .await;
        assert_eq!(state(&failed), "failed", "{failed}");
        assert!(failed.to_string().contains("ton-kho.csv"), "{failed}");

        eval.project_folder("missing", &[(path, "ma,so_luong\nSP01,1\n")]);
        eval.workflow_command(&id, "retry").await;
        let retried = eval
            .wait_workflow(&id, &["completed", "failed"], Duration::from_secs(60))
            .await;
        let read = retried["attempts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| a["nodeId"] == "read" && a["status"] == "succeeded");
        assert!(read, "{retried}");
        eval.stop().await;
    }
}
