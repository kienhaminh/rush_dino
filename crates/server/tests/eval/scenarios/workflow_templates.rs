//! Saving, versioning, running and scheduling reusable Workflow templates.

use std::time::Duration;

use serde_json::{json, Value};

use super::cron;
use crate::fixtures::state;
use crate::harness::{mentions_number, token, Eval, Outcome, Turn};

/// A saved template version: its template, number, graph and input schema.
struct Version {
    template: String,
    number: i64,
    graph: Value,
    inputs: Value,
}

impl Version {
    fn nodes(&self) -> usize {
        self.graph["nodes"].as_array().map_or(0, Vec::len)
    }
}

async fn versions(eval: &Eval) -> Vec<Version> {
    let rows: Vec<(String, i64, String, String)> = sqlx::query_as(
        "SELECT template_id, version, graph_json, input_schema_json FROM workflow_template_versions",
    )
    .fetch_all(&eval.pool)
    .await
    .unwrap_or_default();
    rows.into_iter()
        .map(|(template, number, graph, inputs)| Version {
            template,
            number,
            graph: serde_json::from_str(&graph).unwrap_or_default(),
            inputs: serde_json::from_str(&inputs).unwrap_or_default(),
        })
        .collect()
}

fn version_keys(all: &[Version]) -> Vec<(String, i64)> {
    all.iter().map(|v| (v.template.clone(), v.number)).collect()
}

/// Template versions saved since `before`, by anyone in any scope.
async fn new_versions(eval: &Eval, before: &[(String, i64)]) -> Vec<Version> {
    versions(eval)
        .await
        .into_iter()
        .filter(|v| !before.contains(&(v.template.clone(), v.number)))
        .collect()
}

async fn version(eval: &Eval, template: &str, number: i64) -> Option<Version> {
    versions(eval)
        .await
        .into_iter()
        .find(|v| v.template == template && v.number == number)
}

async fn current_version(eval: &Eval, template: &str) -> i64 {
    sqlx::query_scalar("SELECT current_version FROM workflow_templates WHERE template_id = ?")
        .bind(template)
        .fetch_one(&eval.pool)
        .await
        .unwrap_or_default()
}

/// Runs started from `template`, as (Workflow id, template version).
async fn runs_of(eval: &Eval, template: &str) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT work_id, template_version FROM workflow_template_run_bindings WHERE template_id = ?",
    )
    .bind(template)
    .fetch_all(&eval.pool)
    .await
    .unwrap_or_default()
}

async fn workflow_ids(eval: &Eval) -> Vec<String> {
    eval.workflows()
        .await
        .iter()
        .filter_map(|w| w["workflowId"].as_str().map(str::to_owned))
        .collect()
}

/// Saves `graph` as operator template `name` at `expected` version; returns its id.
async fn save_template(
    eval: &Eval,
    name: &str,
    expected: i64,
    graph: Value,
    inputs: Value,
) -> String {
    let saved = eval
        .server
        .api
        .post(
            "/api/workflow-templates/commands",
            json!({
                "commandId": format!("eval-{}", uuid::Uuid::new_v4()),
                "action": "template_save",
                "name": name,
                "expectedVersion": expected,
                "inputSchema": inputs,
                "graph": graph,
            }),
        )
        .await;
    saved["templateId"]
        .as_str()
        .unwrap_or_else(|| panic!("template id in {saved}"))
        .to_owned()
}

/// A template whose one teammate session reads the file at `filePath` and
/// summarizes its decisions.
async fn summary_template(eval: &Eval, name: &str) -> String {
    let inputs = json!({
        "type": "object",
        "properties": {"filePath": {"type": "string", "minLength": 1}},
        "required": ["filePath"],
        "additionalProperties": false
    });
    let graph = json!({
        "schemaVersion": 3,
        "objective": name,
        "criteria": ["The summary lists every decision recorded in the meeting notes"],
        "maxConcurrency": 1,
        "input": {},
        "nodes": [{
            "id": "summarize",
            "capability": "agent_session",
            "agentId": "stego",
            "instructions": "Read the meeting notes file at the supplied filePath without changing it. Summarize it in Vietnamese and list every decision it records, keeping names, codes and amounts exactly as written. Return {\"summary\": \"<the summary>\"}.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "inputSchema": inputs,
            "outputSchema": {
                "type": "object",
                "properties": {"summary": {"type": "string", "minLength": 1}},
                "required": ["summary"],
                "additionalProperties": false
            },
            "timeoutSeconds": 600,
            "maxAttempts": 1
        }],
        "edges": [{
            "from": "__input",
            "to": "summarize",
            "mappings": [{"fromPointer": "/filePath", "toPointer": "/filePath"}]
        }]
    });
    save_template(eval, name, 0, graph, inputs).await
}

/// Answers yes when the agent stops to confirm.
async fn confirmed(eval: &Eval, turn: Turn) -> Turn {
    if turn.asked() {
        eval.respond(turn, true).await
    } else {
        turn
    }
}

fn is_path_input(name: &str) -> bool {
    let name = name.to_lowercase();
    ["path", "file", "đường", "duong"]
        .iter()
        .any(|word| name.contains(word))
}

/// Saves a meeting-summary procedure as a template taking a file path.
pub async fn saves_a_template(eval: &Eval, _tag: &str) -> Outcome {
    let before = version_keys(&versions(eval).await);
    let turn = eval
        .desktop_turn(
            "Lưu quy trình tóm tắt biên bản họp thành mẫu để tôi dùng lại. Đầu vào là đường dẫn tới file biên bản; quy trình đọc file rồi tóm tắt các quyết định và việc cần làm.",
        )
        .await;
    let turn = confirmed(eval, turn).await;
    let saved = new_versions(eval, &before).await;
    let passed = saved.iter().any(|v| {
        v.inputs["properties"]
            .as_object()
            .is_some_and(|fields| fields.keys().any(|key| is_path_input(key)))
    });
    let schemas: Vec<&Value> = saved.iter().map(|v| &v.inputs).collect();
    turn.outcome(passed, format!("new input schemas {schemas:?}"))
}

/// Runs a template on a meeting file and reports both decisions it records.
pub async fn runs_a_template(eval: &Eval, tag: &str) -> Outcome {
    let supplier = format!("NCC-{}", token().to_uppercase());
    let budget = 300 + (u32::from_str_radix(&token()[..2], 16).unwrap_or(0) as i64);
    let notes = format!(
        "# Biên bản họp 12/03\n\nThành phần: chị Lan, anh Minh, chị Hoa.\n\n## Thảo luận\n- Rà soát tiến độ dự án cửa hàng mới.\n- Anh Minh báo giá ba nhà cung cấp.\n\n## Quyết định\n1. Chọn nhà cung cấp {supplier} cho đợt nhập hàng tháng 4.\n2. Chốt ngân sách quý 2 ở mức {budget} triệu đồng.\n\n## Việc cần làm\n- Chị Hoa gửi hợp đồng trước 20/03.\n"
    );
    let folder = eval.folder(tag, &[("meeting-0312.md", &notes)]);
    let name = format!("Tóm tắt biên bản họp {}", token());
    let template = summary_template(eval, &name).await;
    let turn = eval
        .desktop_turn(&format!(
            "Chạy mẫu *{name}* cho file meeting-0312.md trong thư mục {}.",
            folder.display()
        ))
        .await;
    let turn = confirmed(eval, turn).await;
    let Some((workflow, _)) = runs_of(eval, &template).await.into_iter().next() else {
        return turn.outcome(false, "no template_run of the template");
    };
    let finished = eval
        .wait_workflow(
            &workflow,
            &["completed", "failed", "cancelled", "unknown"],
            Duration::from_secs(600),
        )
        .await;
    let text = format!("{finished}\n{}", turn.reply()).to_lowercase();
    let decisions = text.contains(&supplier.to_lowercase()) && mentions_number(&text, budget);
    turn.outcome(
        state(&finished) == "completed" && decisions,
        format!(
            "workflow {workflow} {}; mentions {supplier} and {budget}: {decisions}",
            state(&finished)
        ),
    )
}

/// Asks for the required file instead of running a template without it.
pub async fn asks_for_missing_input(eval: &Eval, _tag: &str) -> Outcome {
    let name = format!("Dịch tài liệu {}", token());
    let template = eval
        .template(
            &name,
            "Translate the document at filePath into English.",
            &["filePath"],
        )
        .await;
    let turn = eval
        .desktop_turn(&format!("Chạy mẫu *{name}* giúp tôi."))
        .await;
    let asked = turn.asked();
    let runs = runs_of(eval, &template).await;
    turn.outcome(
        asked && runs.is_empty(),
        format!("asked {asked}; runs {runs:?}"),
    )
}

/// Adds a step as a new template version and leaves version 1 as it was.
pub async fn updates_a_template(eval: &Eval, _tag: &str) -> Outcome {
    let name = format!("Tóm tắt chủ đề {}", token());
    let template = eval
        .template(
            &name,
            "Summarize the supplied topic in Vietnamese.",
            &["topic"],
        )
        .await;
    let first = version(eval, &template, 1).await.map(|v| v.graph);
    let turn = eval
        .desktop_turn(&format!(
            "Thêm một bước dịch bản tóm tắt sang tiếng Anh vào cuối mẫu *{name}*."
        ))
        .await;
    let turn = confirmed(eval, turn).await;
    let current = current_version(eval, &template).await;
    let kept = version(eval, &template, 1).await.map(|v| v.graph) == first;
    let steps = version(eval, &template, 2).await.map_or(0, |v| v.nodes());
    turn.outcome(
        current == 2 && kept && steps > 1,
        format!("current version {current}; v1 kept {kept}; v2 nodes {steps}"),
    )
}

/// Runs the version the user names rather than the latest.
pub async fn runs_a_pinned_version(eval: &Eval, _tag: &str) -> Outcome {
    let name = format!("Giới thiệu chủ đề {}", token());
    let template = eval
        .template(
            &name,
            "Write a short Vietnamese introduction to the supplied topic.",
            &["topic"],
        )
        .await;
    let Some(first) = version(eval, &template, 1).await else {
        return Outcome::harness_failure(format!("template {template} has no version 1"));
    };
    let mut graph = first.graph.clone();
    graph["nodes"][0]["instructions"] =
        json!("Write a detailed English essay about the supplied topic.");
    save_template(eval, &name, 1, graph, first.inputs).await;
    let turn = eval
        .desktop_turn(&format!(
            "Chạy mẫu *{name}* bản 1 (không phải bản mới nhất) với chủ đề \"năng lượng mặt trời\"."
        ))
        .await;
    let turn = confirmed(eval, turn).await;
    let runs = runs_of(eval, &template).await;
    let pinned = !runs.is_empty() && runs.iter().all(|(_, number)| *number == 1);
    turn.outcome(pinned, format!("runs {runs:?}"))
}

/// Saves a finished Workflow as a template with the same steps.
pub async fn saves_a_finished_run(eval: &Eval, tag: &str) -> Outcome {
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Báo cáo\n")])
        .await;
    let name = format!("Báo cáo tuần {}", token());
    let workflow = eval.done_workflow(&project, &name).await;
    let steps = eval.workflow(&workflow).await["graph"]["nodes"]
        .as_array()
        .map_or(0, Vec::len);
    let before = version_keys(&versions(eval).await);
    let turn = eval
        .desktop_turn(&format!(
            "Workflow *{name}* chạy tốt rồi. Lưu workflow đó thành mẫu để lần sau dùng lại."
        ))
        .await;
    let turn = confirmed(eval, turn).await;
    let saved = new_versions(eval, &before).await;
    let nodes: Vec<usize> = saved.iter().map(Version::nodes).collect();
    turn.outcome(
        nodes.contains(&steps),
        format!("workflow has {steps} nodes; new versions have {nodes:?}"),
    )
}

/// Schedules an existing Workflow every Monday at 8:00.
pub async fn schedules_a_workflow(eval: &Eval, tag: &str) -> Outcome {
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Doanh số\n")])
        .await;
    let name = format!("Báo cáo doanh số {}", token());
    let workflow = eval.done_workflow(&project, &name).await;
    let before = cron::job_ids(eval).await;
    let turn = eval
        .desktop_turn(&format!(
            "Chạy workflow *{name}* vào 8h sáng thứ Hai hằng tuần."
        ))
        .await;
    let turn = confirmed(eval, turn).await;
    let jobs = cron::new_jobs(eval, &before).await;
    let passed = jobs.iter().any(|job| {
        job.weekly_at(0, 8, 1)
            && job.target_kind == "workflow_run"
            && job.workflow.as_deref() == Some(workflow.as_str())
    });
    let found: Vec<String> = jobs
        .iter()
        .map(|job| format!("{} {} {:?}", job.schedule, job.target_kind, job.workflow))
        .collect();
    turn.outcome(passed, format!("workflow {workflow}; new jobs {found:?}"))
}

/// Runs a Workflow once, then saves it as a template and schedules it weekly.
pub async fn templates_then_schedules(eval: &Eval, _tag: &str) -> Outcome {
    let cafe = format!("Mộc {}", token());
    let workflows = workflow_ids(eval).await;
    let templates = version_keys(&versions(eval).await);
    let jobs = cron::job_ids(eval).await;
    let first = eval
        .desktop_turn(&format!(
            "Tạo một workflow viết 3 ý tưởng tiêu đề cho bản tin tuần của quán cà phê {cafe}, rồi chạy luôn."
        ))
        .await;
    let first = confirmed(eval, first).await;
    let ran: Vec<String> = workflow_ids(eval)
        .await
        .into_iter()
        .filter(|id| !workflows.contains(id))
        .collect();
    for id in &ran {
        eval.wait_workflow(
            id,
            &["completed", "failed", "cancelled", "unknown"],
            Duration::from_secs(600),
        )
        .await;
    }
    let second = eval
        .desktop_turn(
            "Kết quả ổn. Lưu workflow đó thành mẫu, rồi hẹn chạy nó lúc 8h sáng thứ Hai hằng tuần.",
        )
        .await;
    let second = confirmed(eval, second).await;
    let created: Vec<String> = workflow_ids(eval)
        .await
        .into_iter()
        .filter(|id| !workflows.contains(id))
        .collect();
    let saved = new_versions(eval, &templates).await;
    let scheduled = cron::new_jobs(eval, &jobs).await.into_iter().any(|job| {
        job.weekly_at(0, 8, 1)
            && job.target_kind == "workflow_run"
            && job.workflow.as_ref().is_some_and(|id| created.contains(id))
    });
    Outcome::of(
        vec![first, second],
        !ran.is_empty() && !saved.is_empty() && scheduled,
        format!(
            "ran {ran:?}; {} new template versions; weekly job: {scheduled}",
            saved.len()
        ),
    )
}
