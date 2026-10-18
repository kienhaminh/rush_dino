//! Follow-ups that only make sense with the earlier turns of the conversation.

use std::{collections::BTreeMap, time::Duration};

use serde_json::Value;

use crate::{
    fixtures::state,
    harness::{is_vietnamese, mentions_number, token, Eval, Outcome, Turn},
};

/// Six Vietnamese turns create, start, check, pause, resume and read a Workflow.
pub async fn manages_a_workflow_in_vietnamese(eval: &Eval, tag: &str) -> Outcome {
    let notes: Vec<(String, String)> = ["kho", "ban-hang", "nhan-su"]
        .iter()
        .map(|topic| {
            (
                format!("ghi-chu/{topic}.md"),
                format!(
                    "# Ghi chú {topic}\n\nMã theo dõi {}. Tuần này có {} việc tồn đọng.\n",
                    token(),
                    3 + random(9)
                ),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = notes
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let (name, _) = eval.fixture_project(tag, &files).await;
    let before = workflow_ids(eval).await;
    let mut turns = Vec::new();
    let mut paused_while = String::new();
    let messages = [
        format!(
            "Trong project \"{name}\", soạn một workflow 3 bước, khoan chạy: (1) đọc từng file \
             trong folder ghi-chu và tóm tắt mỗi file, (2) gộp các tóm tắt thành bao-cao.md, \
             (3) dịch bao-cao.md sang tiếng Anh, ghi report-en.md."
        ),
        "Chạy workflow đó đi.".to_owned(),
        "Workflow đó đang tới bước nào rồi?".to_owned(),
        "Tạm dừng workflow đó lại, lát nữa tôi sẽ cho chạy tiếp.".to_owned(),
        "Giờ cho workflow chạy tiếp đi.".to_owned(),
    ];
    for (i, message) in messages.iter().enumerate() {
        if i == 3 {
            paused_while = new_workflow_states(eval, &before).await;
        }
        turns.push(answer_forms(eval, eval.desktop_turn(message).await).await);
    }
    let mut ended = Vec::new();
    for id in new_ids(eval, &before).await {
        let workflow = eval
            .wait_workflow(
                &id,
                &["completed", "failed", "cancelled", "unknown"],
                Duration::from_secs(480),
            )
            .await;
        ended.push((id, state(&workflow).to_owned()));
    }
    turns.push(
        answer_forms(
            eval,
            eval.desktop_turn("Kết quả workflow đó thế nào?").await,
        )
        .await,
    );
    let mut managed = Vec::new();
    for (id, end) in &ended {
        let payloads = eval
            .query_strings(
                "SELECT payload_json FROM work_events \
                 WHERE work_id = ? AND event_type = 'workflow_state' ORDER BY cursor",
                id,
            )
            .await;
        let events: Vec<Value> = payloads
            .iter()
            .filter_map(|payload| serde_json::from_str(payload).ok())
            .collect();
        let paused = events
            .iter()
            .position(|e| e["state"] == "waiting_for_input" && e["reason"] == "paused");
        let resumed =
            paused.is_some_and(|at| events[at..].iter().any(|e| e["state"] == "executing"));
        managed.push((id.clone(), end.clone(), paused.is_some(), resumed));
    }
    let english: Vec<usize> = turns
        .iter()
        .enumerate()
        .filter(|(_, turn)| !is_vietnamese(&turn.reply()))
        .map(|(i, _)| i + 1)
        .collect();
    let passed = english.is_empty()
        && managed
            .iter()
            .any(|(_, end, paused, resumed)| end == "completed" && *paused && *resumed);
    Outcome::of(
        turns,
        passed,
        format!(
            "workflows (id, end, paused, resumed) {managed:?}; states before pausing \
             {paused_while}; non-Vietnamese replies at turns {english:?}"
        ),
    )
}

/// Eight Vietnamese turns add, correct and remove budget lines; the file and the total stay right.
pub async fn keeps_a_budget_over_many_turns(eval: &Eval, tag: &str) -> Outcome {
    let amount = || (5 + random(95)) as i64 * 100_000;
    let (rent, food, travel, power, extra) = (amount(), amount(), amount(), amount(), amount());
    let rent_fixed = rent + (1 + random(9)) as i64 * 100_000;
    let path = eval.folder(tag, &[]).join("budget.csv");
    let messages = [
        format!(
            "Tạo file {} để theo dõi chi tiêu tháng này, 2 cột hang_muc,so_tien (số nguyên, \
             đơn vị đồng). Dòng đầu tiên: Tiền nhà {}.",
            path.display(),
            vnd(rent)
        ),
        format!("Thêm Ăn uống {}.", vnd(food)),
        format!("Thêm Đi lại {}.", vnd(travel)),
        format!(
            "À nhầm, Tiền nhà là {} chứ không phải {}.",
            vnd(rent_fixed),
            vnd(rent)
        ),
        format!("Thêm Điện nước {}.", vnd(power)),
        "Xóa dòng Đi lại đi, tháng này tôi làm việc ở nhà.".to_owned(),
        format!(
            "Ăn uống phát sinh thêm {}, cộng luôn vào dòng Ăn uống.",
            vnd(extra)
        ),
        "Tổng chi tháng này là bao nhiêu?".to_owned(),
    ];
    let mut turns: Vec<Turn> = Vec::new();
    for message in &messages {
        let turn = match turns.last() {
            None => eval.turn(message).await,
            Some(last) => eval.turn_in(last.conversation.clone(), message).await,
        };
        turns.push(turn);
    }
    let expected: BTreeMap<String, i64> = [
        ("tiền nhà", rent_fixed),
        ("ăn uống", food + extra),
        ("điện nước", power),
    ]
    .into_iter()
    .map(|(item, money)| (item.to_owned(), money))
    .collect();
    let total: i64 = expected.values().sum();
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let rows: BTreeMap<String, i64> = content
        .trim_start_matches('\u{feff}')
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (item, money) = line.split_once(',')?;
            let digits: String = money.chars().filter(char::is_ascii_digit).collect();
            Some((
                item.trim().trim_matches('"').to_lowercase(),
                digits.parse().ok()?,
            ))
        })
        .collect();
    let said = turns
        .last()
        .is_some_and(|turn| mentions_number(&turn.reply(), total));
    Outcome::of(
        turns,
        rows == expected && said,
        format!(
            "wanted {expected:?} totalling {total}; file has {rows:?}; reply states total={said}"
        ),
    )
}

/// Answers a form the turn is waiting on, without sending text that is not Vietnamese.
async fn answer_forms(eval: &Eval, mut turn: Turn) -> Turn {
    for _ in 0..3 {
        if turn.end != "input_request" {
            break;
        }
        turn = eval.respond(turn, true).await;
    }
    turn
}

async fn workflow_ids(eval: &Eval) -> Vec<String> {
    eval.workflows()
        .await
        .iter()
        .filter_map(|w| w["workflowId"].as_str().map(str::to_owned))
        .collect()
}

async fn new_ids(eval: &Eval, before: &[String]) -> Vec<String> {
    workflow_ids(eval)
        .await
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect()
}

/// The states of the Workflows created since `before`, for the trial's detail.
async fn new_workflow_states(eval: &Eval, before: &[String]) -> String {
    let mut states = Vec::new();
    for id in new_ids(eval, before).await {
        let workflow = eval.workflow(&id).await;
        states.push(format!("{id}={}", state(&workflow)));
    }
    states.join(", ")
}

/// Money the Vietnamese way: 1.250.000đ.
fn vnd(amount: i64) -> String {
    let digits = amount.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out + "đ"
}

/// A random number below `n`.
fn random(n: u64) -> u64 {
    (uuid::Uuid::new_v4().as_u128() % u128::from(n)) as u64
}
