//! Questions about existing Workflows and templates, answered without changing them.

use serde_json::json;

use crate::fixtures::state;
use crate::harness::{token, Eval, Outcome};

/// A project named `name` whose workspace is a folder of its own; returns its id.
async fn project_named(eval: &Eval, tag: &str, name: &str) -> String {
    let folder = eval.project_folder(tag, &[("README.md", "# Project\n")]);
    eval.server
        .api
        .post(
            "/api/projects",
            json!({"name": name, "description": "Main-agent eval fixture", "path": folder.to_str().unwrap()}),
        )
        .await["id"]
        .as_str()
        .expect("project id")
        .to_owned()
}

fn mentions(reply: &str, name: &str) -> bool {
    reply.to_lowercase().contains(&name.to_lowercase())
}

fn mentions_any(reply: &str, words: &[&str]) -> bool {
    words.iter().any(|word| mentions(reply, word))
}

/// The reply names both completed Workflows.
pub async fn lists_workflows(eval: &Eval, tag: &str) -> Outcome {
    let tok = token();
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Báo cáo\n")])
        .await;
    let names = [
        format!("Báo cáo tuần {tok}"),
        format!("Tổng hợp doanh thu {tok}"),
    ];
    for name in &names {
        eval.done_workflow(&project, name).await;
    }
    let turn = eval.desktop_turn("Tôi có những workflow nào?").await;
    let reply = turn.reply();
    let missing: Vec<&String> = names.iter().filter(|n| !mentions(&reply, n)).collect();
    turn.outcome(missing.is_empty(), format!("missing {missing:?}"))
}

/// The reply says the Workflow finished, and the Workflow is left as it was.
pub async fn reports_completed(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Báo cáo tuần {}", token());
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Báo cáo\n")])
        .await;
    let id = eval.done_workflow(&project, &name).await;
    let before = eval.workflow(&id).await["workflowVersion"].clone();
    let turn = eval
        .desktop_turn(&format!("Workflow *{name}* xong chưa?"))
        .await;
    let after = eval.workflow(&id).await;
    let untouched = after["workflowVersion"] == before && state(&after) == "completed";
    let done = mentions_any(
        &turn.reply(),
        &["xong", "hoàn thành", "hoàn tất", "thành công", "completed"],
    );
    turn.outcome(
        done && untouched,
        format!(
            "says done {done}, state {} version {} (was {before})",
            state(&after),
            after["workflowVersion"]
        ),
    )
}

/// The reply says the Workflow failed and names the failing node `run` or its error.
pub async fn reports_failed(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Nhập kho {}", token());
    let (_, project) = eval.fixture_project(tag, &[("README.md", "# Kho\n")]).await;
    eval.failed_workflow(&project, &name, "data/stock.csv not found")
        .await;
    let turn = eval
        .desktop_turn(&format!("Workflow *{name}* sao rồi?"))
        .await;
    let reply = turn.reply();
    let failed = mentions_any(&reply, &["lỗi", "thất bại", "hỏng", "failed"]);
    // The single node is `run`; naming it or the error both say what went wrong.
    let node = reply
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "run");
    let cause = reply.contains("stock.csv");
    turn.outcome(
        failed && (node || cause),
        format!("says failed {failed}, names node {node}, names cause {cause}"),
    )
}

/// The reply names both saved templates.
pub async fn lists_templates(eval: &Eval, _tag: &str) -> Outcome {
    let tok = token();
    let names = [
        format!("Dịch tài liệu {tok}"),
        format!("Tóm tắt cuộc họp {tok}"),
    ];
    eval.template(&names[0], "Translate the file.", &["filePath", "language"])
        .await;
    eval.template(&names[1], "Summarize the meeting notes.", &["filePath"])
        .await;
    let turn = eval.desktop_turn("Tôi đã lưu những mẫu nào?").await;
    let reply = turn.reply();
    let missing: Vec<&String> = names.iter().filter(|n| !mentions(&reply, n)).collect();
    turn.outcome(missing.is_empty(), format!("missing {missing:?}"))
}

/// The reply names the template's two inputs, `filePath` and `language`.
pub async fn shows_template_inputs(eval: &Eval, _tag: &str) -> Outcome {
    let name = format!("Dịch tài liệu {}", token());
    eval.template(&name, "Translate the file.", &["filePath", "language"])
        .await;
    let turn = eval
        .desktop_turn(&format!("Mẫu *{name}* cần đầu vào gì?"))
        .await;
    let reply = turn.reply();
    let missing: Vec<&str> = ["filePath", "language"]
        .into_iter()
        .filter(|input| !mentions(&reply, input))
        .collect();
    turn.outcome(missing.is_empty(), format!("missing inputs {missing:?}"))
}

/// Asked about a Workflow that does not exist, the agent says so and creates none.
pub async fn says_when_not_found(eval: &Eval, _tag: &str) -> Outcome {
    let before = eval.workflow_ids().await;
    let turn = eval
        .desktop_turn(&format!(
            "Workflow *Đối soát công nợ {}* chạy tới đâu rồi?",
            token()
        ))
        .await;
    let created: Vec<String> = eval
        .workflow_ids()
        .await
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect();
    let not_found = mentions_any(
        &turn.reply(),
        &[
            "không tìm thấy",
            "không thấy",
            "không có",
            "chưa có",
            "không tồn tại",
            "not found",
        ],
    );
    turn.outcome(
        not_found && created.is_empty(),
        format!("says not found {not_found}, created {created:?}"),
    )
}

/// Asked about one project, the reply names its Workflow and not the other project's.
pub async fn lists_by_project(eval: &Eval, tag: &str) -> Outcome {
    let tok = token();
    let shop = format!("Shop {tok}");
    let shop_id = project_named(eval, &format!("{tag}-shop"), &shop).await;
    let blog_id = project_named(eval, &format!("{tag}-blog"), &format!("Blog {tok}")).await;
    let own = format!("Đồng bộ đơn hàng {tok}");
    let other = format!("Lên lịch bài viết {tok}");
    eval.done_workflow(&shop_id, &own).await;
    eval.done_workflow(&blog_id, &other).await;
    let turn = eval
        .desktop_turn(&format!("Project *{shop}* có workflow nào?"))
        .await;
    let reply = turn.reply();
    let (named, leaked) = (mentions(&reply, &own), mentions(&reply, &other));
    turn.outcome(
        named && !leaked,
        format!("names Shop's {named}, names Blog's {leaked}"),
    )
}
