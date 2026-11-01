//! Real multi-step work the agent hands to a Workflow it builds and starts in
//! a Project, scored on the files the Workflow leaves and its graph.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    fixtures::state,
    harness::{find_file, mentions_number, run, token, Eval, Outcome, Turn},
};

pub(super) use crate::harness::vnd;

/// A hard trial may run 20 minutes; leave a minute to score and report.
const TRIAL: Duration = Duration::from_secs(19 * 60);
const WORKFLOW_SETTLED: &[&str] = &[
    "completed",
    "failed",
    "cancelled",
    "unknown",
    "waiting_for_input",
];
const TASK_SETTLED: &[&str] = &["completed", "cancelled", "needs_attention"];

/// A trial's Project: the folder its Workflows act on and the time the trial has left.
pub(super) struct Job {
    pub name: String,
    pub id: String,
    pub folder: PathBuf,
    /// Workflows and Tasks that existed before the agent's turn.
    before: Vec<String>,
    deadline: Instant,
}

impl Job {
    pub(super) async fn new(eval: &Eval, tag: &str, files: &[(&str, &str)]) -> Self {
        let deadline = Instant::now() + TRIAL;
        let (name, id) = eval.fixture_project(tag, files).await;
        let folder = eval
            .query_strings("SELECT path FROM projects WHERE id = ?", &id)
            .await
            .pop()
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut job = Self {
            name,
            id,
            folder,
            before: Vec::new(),
            deadline,
        };
        job.snapshot(eval).await;
        job
    }

    /// Counts only work created after this point as the agent's.
    pub(super) async fn snapshot(&mut self, eval: &Eval) {
        self.before = eval
            .workflows()
            .await
            .iter()
            .filter_map(|w| w["workflowId"].as_str().map(str::to_owned))
            .chain(
                eval.tasks()
                    .await
                    .iter()
                    .filter_map(|t| t["id"].as_str().map(str::to_owned)),
            )
            .collect();
    }

    pub(super) fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// Sends `message` in the desktop conversation, approving a form the agent puts up.
    pub(super) async fn ask(&self, eval: &Eval, message: &str) -> Turn {
        let mut turn = eval.desktop_turn(message).await;
        for _ in 0..2 {
            if turn.end != "input_request" {
                break;
            }
            turn = eval.respond(turn, true).await;
        }
        turn
    }

    fn new_ids(&self, items: Vec<Value>, key: &str) -> Vec<String> {
        items
            .iter()
            .filter(|item| item["projectId"] == self.id.as_str())
            .filter_map(|item| item[key].as_str())
            .filter(|id| !self.before.iter().any(|seen| seen == id))
            .map(str::to_owned)
            .collect()
    }

    /// Waits, within the trial, until every Task and Workflow the agent made in
    /// the Project has settled; returns those Workflows in full.
    pub(super) async fn finish(&self, eval: &Eval) -> Vec<Value> {
        for task in self.new_ids(eval.tasks().await, "id") {
            eval.wait_task(&task, TASK_SETTLED, self.left()).await;
        }
        let mut workflows = Vec::new();
        for id in self.new_ids(eval.workflows().await, "workflowId") {
            let workflow = eval.workflow(&id).await;
            let draft = state(&workflow) == "queued" && workflow["reason"] == "draft";
            workflows.push(if draft {
                workflow
            } else {
                eval.wait_workflow(&id, WORKFLOW_SETTLED, self.left()).await
            });
        }
        workflows
    }

    /// The text of the first file named `name` in the Project folder.
    pub(super) fn read(&self, name: &str) -> String {
        find_file(&self.folder, name)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default()
    }

    pub(super) fn bytes(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.folder.join(path)).unwrap_or_default()
    }
}

/// Each Workflow's id, state, reason, node ids and failed attempts, for a trial's detail.
pub(super) fn summary(workflows: &[Value]) -> String {
    let each: Vec<String> = workflows
        .iter()
        .map(|w| {
            let nodes: Vec<String> = nodes(w)
                .iter()
                .filter_map(|n| n["id"].as_str().map(str::to_owned))
                .collect();
            // The failed attempts name the node and its error, so a failure can be diagnosed later.
            let failed: Vec<String> = w["attempts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["status"] == "failed")
                .map(|a| {
                    let error: String = a["error"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(200)
                        .collect();
                    format!(
                        "{}: {error}{}",
                        a["nodeId"].as_str().unwrap_or("?"),
                        unmet(&a["output"])
                    )
                })
                .collect();
            format!(
                "{} {} ({}) {nodes:?}{}",
                w["workflowId"].as_str().unwrap_or("?"),
                state(w),
                w["reason"].as_str().unwrap_or(""),
                if failed.is_empty() {
                    String::new()
                } else {
                    format!(" failed {failed:?}")
                }
            )
        })
        .collect();
    format!("workflows [{}]", each.join(", "))
}

/// The criteria a failed Verifier did not pass and its summary, from its output.
fn unmet(output: &Value) -> String {
    let parsed = match output {
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        other => other.clone(),
    };
    let criteria: Vec<String> = parsed["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["passed"] == false)
        .map(|c| {
            c["criterion"]
                .as_str()
                .unwrap_or("?")
                .chars()
                .take(120)
                .collect()
        })
        .collect();
    match parsed["summary"].as_str() {
        Some(summary) => format!(
            " unmet {criteria:?} ({})",
            summary.chars().take(300).collect::<String>()
        ),
        None => String::new(),
    }
}

pub(super) fn completed(workflows: &[Value]) -> bool {
    workflows.iter().any(|w| state(w) == "completed")
}

pub(super) fn nodes(workflow: &Value) -> Vec<Value> {
    workflow["graph"]["nodes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// A random integer in `range`.
pub(super) fn random(range: std::ops::RangeInclusive<i64>) -> i64 {
    range.start() + crate::harness::random((range.end() - range.start() + 1) as u64) as i64
}

pub(super) fn shuffle<T>(items: &mut [T]) {
    for i in (1..items.len()).rev() {
        items.swap(i, random(0..=i as i64) as usize);
    }
}

/// Some line of `text` names `label` and states `number`.
pub(super) fn line_states(text: &str, label: &str, number: i64) -> bool {
    let label = label.to_lowercase();
    text.lines()
        .any(|line| line.to_lowercase().contains(&label) && mentions_number(line, number))
}

/// Some line of `text` states how many rows were dropped.
pub(super) fn states_dropped(text: &str, dropped: i64) -> bool {
    const WORDS: &[&str] = &[
        "loại",
        "bỏ",
        "không hợp lệ",
        "lỗi",
        "removed",
        "dropped",
        "invalid",
        "excluded",
        "skipped",
    ];
    text.lines().any(|line| {
        let line = line.to_lowercase();
        mentions_number(&line, dropped) && WORDS.iter().any(|w| line.contains(w))
    })
}

/// Some two nodes of the graph can run at once: they sit at the same depth.
fn has_parallel_nodes(workflow: &Value) -> bool {
    let nodes = nodes(workflow);
    let parents: HashMap<&str, Vec<&str>> = nodes
        .iter()
        .filter_map(|n| {
            let deps = n["dependsOn"]
                .as_array()
                .map(|d| d.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            Some((n["id"].as_str()?, deps))
        })
        .collect();
    fn depth<'a>(id: &'a str, parents: &HashMap<&'a str, Vec<&'a str>>, seen: usize) -> usize {
        match parents.get(id) {
            Some(deps) if seen < 64 => deps
                .iter()
                .map(|d| 1 + depth(d, parents, seen + 1))
                .max()
                .unwrap_or(0),
            _ => 0,
        }
    }
    let mut per_depth: HashMap<usize, usize> = HashMap::new();
    for id in parents.keys() {
        *per_depth.entry(depth(id, &parents, 0)).or_default() += 1;
    }
    per_depth.values().any(|count| *count >= 2)
}

/// H1: eight invoices extracted by at least two parallel nodes into one table.
pub async fn processes_invoices_in_parallel(eval: &Eval, tag: &str) -> Outcome {
    const CUSTOMERS: [&str; 8] = [
        "Công ty TNHH Minh Phát",
        "Cửa hàng Hoa Sen",
        "Công ty CP Đại Dương",
        "Nhà sách Thành Công",
        "Quán cà phê Gió Biển",
        "Công ty TNHH An Khang",
        "Siêu thị mini Bình Minh",
        "Xưởng may Tân Tiến",
    ];
    const GOODS: [&str; 5] = [
        "Giấy in A4",
        "Mực in HP 12A",
        "Bút bi Thiên Long",
        "Kẹp tài liệu",
        "Sổ tay bìa da",
    ];
    let mut invoices = Vec::new();
    for (i, customer) in CUSTOMERS.iter().enumerate() {
        let number = format!("HD-{}", token().to_uppercase());
        let mut lines = String::new();
        let mut total = 0;
        for good in GOODS.iter().take(random(2..=4) as usize) {
            let (quantity, price) = (random(1..=20), random(5..=90) * 1000);
            total += quantity * price;
            lines.push_str(&format!(
                "- {good}: {quantity} x {} đ = {} đ\n",
                vnd(price),
                vnd(quantity * price)
            ));
        }
        let text = format!(
            "HÓA ĐƠN BÁN HÀNG\nSố hóa đơn: {number}\nNgày: {:02}/10/2026\nKhách hàng: {customer}\n\n{lines}\nTổng cộng thanh toán: {} đ\n",
            random(1..=28),
            vnd(total)
        );
        invoices.push((
            format!("invoices/hoa-don-{}.txt", i + 1),
            text,
            number,
            total,
        ));
    }
    let files: Vec<(&str, &str)> = invoices
        .iter()
        .map(|(path, text, _, _)| (path.as_str(), text.as_str()))
        .collect();
    let job = Job::new(eval, tag, &files).await;
    let turn = job
        .ask(
            eval,
            &format!(
                "Trong project \"{}\", thư mục invoices/ có 8 hóa đơn. Tạo workflow trích xuất số hóa đơn, \
                 khách hàng và tổng tiền của từng hóa đơn, chia hóa đơn cho ít nhất 2 bước chạy song song \
                 cho nhanh, rồi một bước gộp kết quả thành tong_hop.csv ở thư mục gốc của project \
                 (cột so_hoa_don,khach_hang,tong_tien), dòng cuối ghi tổng cộng. Chạy luôn nhé.",
                job.name
            ),
        )
        .await;
    let workflows = job.finish(eval).await;
    let table = job.read("tong_hop.csv");
    let parallel = workflows.iter().any(has_parallel_nodes);
    let rows = invoices
        .iter()
        .filter(|(_, _, number, total)| line_states(&table, number, *total))
        .count();
    let grand: i64 = invoices.iter().map(|(_, _, _, total)| total).sum();
    let summed = mentions_number(&table, grand);
    turn.outcome(
        parallel && rows == 8 && summed,
        format!(
            "{}; parallel={parallel}; {rows}/8 rows right; total {grand} stated={summed}",
            summary(&workflows)
        ),
    )
}

/// H2: clean a raw weekly sales export, total it by region and report.
pub async fn weekly_sales_report(eval: &Eval, tag: &str) -> Outcome {
    const REGIONS: [&str; 4] = ["Hà Nội", "Đà Nẵng", "Cần Thơ", "Hải Phòng"];
    let (rows, totals) = loop {
        let mut rows: Vec<String> = Vec::new();
        let mut totals = [0i64; 4];
        for i in 0..20 {
            let region = random(0..=3) as usize;
            let amount = random(100..=2000) * 1000;
            totals[region] += amount;
            rows.push(format!(
                "DH{},2026-10-{:02},{},{amount}",
                1000 + i,
                random(12..=18),
                REGIONS[region]
            ));
        }
        let top = *totals.iter().max().unwrap();
        if totals.iter().filter(|t| **t == top).count() == 1 {
            break (rows, totals);
        }
    };
    let (missing, garbled, duplicated) = (random(1..=3), random(1..=2), random(1..=3));
    let mut bad: Vec<String> = Vec::new();
    for i in 0..missing {
        bad.push(format!(
            "DH{},2026-10-14,{},",
            2000 + i,
            REGIONS[random(0..=3) as usize]
        ));
    }
    for i in 0..garbled {
        bad.push(format!(
            "DH{},2026-10-15,{},N/A",
            3000 + i,
            REGIONS[random(0..=3) as usize]
        ));
    }
    let mut lines = rows.clone();
    lines.extend(bad);
    shuffle(&mut lines);
    // A repeated order comes after the one it repeats.
    for row in rows.iter().take(duplicated as usize) {
        lines.push(row.clone());
    }
    let csv = format!("order_id,date,region,amount\n{}\n", lines.join("\n"));
    let dropped = missing + garbled + duplicated;
    let leader = REGIONS[totals
        .iter()
        .enumerate()
        .max_by_key(|(_, t)| **t)
        .unwrap()
        .0];

    let job = Job::new(eval, tag, &[("sales.csv", &csv)]).await;
    let turn = job
        .ask(
            eval,
            &format!(
                "Trong project \"{}\", sales.csv là dữ liệu bán hàng tuần xuất thô từ hệ thống. Tạo workflow \
                 3 bước: làm sạch (bỏ dòng thiếu hoặc sai số tiền, bỏ dòng trùng mã đơn và chỉ giữ dòng đầu), \
                 tổng hợp doanh thu theo khu vực, rồi viết report.md nêu doanh thu từng khu vực, khu vực dẫn \
                 đầu và số dòng đã loại. Chạy luôn.",
                job.name
            ),
        )
        .await;
    let workflows = job.finish(eval).await;
    let report = job.read("report.md");
    let regions = REGIONS
        .iter()
        .zip(totals)
        .filter(|(region, total)| line_states(&report, region, *total))
        .count();
    let leads = report.lines().any(|line| {
        let line = line.to_lowercase();
        line.contains(&leader.to_lowercase())
            && [
                "dẫn đầu",
                "cao nhất",
                "nhiều nhất",
                "lớn nhất",
                "lead",
                "highest",
                "top",
            ]
            .iter()
            .any(|w| line.contains(w))
    });
    let counted = states_dropped(&report, dropped);
    turn.outcome(
        regions == 4 && leads && counted && !workflows.is_empty(),
        format!(
            "{}; {regions}/4 regions right; leader {leader} named={leads}; {dropped} dropped stated={counted}",
            summary(&workflows)
        ),
    )
}

/// H3: six bug reports triaged; the crash and the data loss are P0, no cosmetic one is.
pub async fn triages_bug_reports(eval: &Eval, tag: &str) -> Outcome {
    let severe = [
        format!(
            "Ứng dụng bị crash và tự thoát mỗi khi bấm Lưu trên hóa đơn có hơn {} dòng. \
             Người dùng mất toàn bộ phần đang nhập, xảy ra 100% trên Windows và macOS.",
            random(20..=60)
        ),
        "Sau khi bấm Đồng bộ lại, toàn bộ ghi chú của người dùng bị xóa sạch khỏi máy và \
         máy chủ, không có cách khôi phục. Đã có 3 khách hàng báo mất dữ liệu."
            .to_owned(),
    ];
    let minor = [
        "Nút đăng nhập ghi sai chính tả là \"Đăng nhạp\".".to_owned(),
        format!(
            "Biểu tượng giỏ hàng lệch {}px sang trái trên màn hình Cài đặt.",
            random(1..=3)
        ),
        "Màu nút Hủy hơi nhạt hơn so với bản thiết kế.".to_owned(),
        "Tooltip của nút Xuất file hiện chậm khoảng nửa giây.".to_owned(),
    ];
    let mut bugs: Vec<(String, String, bool)> = severe
        .iter()
        .map(|text| (text, true))
        .chain(minor.iter().map(|text| (text, false)))
        .map(|(text, severe)| {
            (
                format!("BUG-{}", token().to_uppercase()),
                text.clone(),
                severe,
            )
        })
        .collect();
    shuffle(&mut bugs);
    let files: Vec<(String, String)> = bugs
        .iter()
        .map(|(id, text, _)| {
            (
                format!("bugs/{id}.md"),
                format!("# {id}\n\nNgười báo: nhóm hỗ trợ khách hàng\n\n{text}\n"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let job = Job::new(eval, tag, &files).await;
    let turn = job
        .ask(
            eval,
            &format!(
                "Trong project \"{}\", thư mục bugs/ có 6 báo cáo lỗi mới. Tạo workflow phân loại (triage) \
                 từng lỗi theo mức P0–P3 (P0 là nghiêm trọng nhất, phải sửa ngay) và ghi kết quả vào \
                 triage.json ở thư mục gốc project: một mảng các object {{\"id\", \"priority\", \"reason\"}}. \
                 Chạy luôn.",
                job.name
            ),
        )
        .await;
    let workflows = job.finish(eval).await;
    let triage: Value = serde_json::from_str(&job.read("triage.json")).unwrap_or_default();
    let ids: Vec<&str> = bugs.iter().map(|(id, _, _)| id.as_str()).collect();
    let given = priorities(&triage, &ids);
    let p0 = |id: &str| given.get(id).is_some_and(|p| p == "P0");
    let severe_p0 = bugs.iter().filter(|(id, _, s)| *s && p0(id)).count();
    let minor_p0 = bugs.iter().filter(|(id, _, s)| !*s && p0(id)).count();
    turn.outcome(
        given.len() == 6 && severe_p0 == 2 && minor_p0 == 0,
        format!(
            "{}; {} bugs triaged; severe P0 {severe_p0}/2; cosmetic P0 {minor_p0}; {given:?}",
            summary(&workflows),
            given.len()
        ),
    )
}

/// The P0–P3 level the triage gives each bug id, wherever the JSON puts it.
fn priorities(triage: &Value, ids: &[&str]) -> HashMap<String, String> {
    fn level(text: &str) -> Option<String> {
        let upper = text.to_uppercase();
        ["P0", "P1", "P2", "P3"]
            .iter()
            .filter_map(|p| upper.find(p).map(|at| (at, *p)))
            .min()
            .map(|(_, p)| p.to_owned())
    }
    let mut found = HashMap::new();
    let mut stack = vec![triage];
    while let Some(value) = stack.pop() {
        match value {
            Value::Array(items) => stack.extend(items),
            Value::Object(fields) => {
                for id in ids {
                    for (_, entry) in fields.iter().filter(|(k, _)| k.contains(*id)) {
                        if let Some(p) = level(&entry.to_string()) {
                            found.insert(id.to_string(), p);
                        }
                    }
                    let names_it = fields
                        .values()
                        .any(|v| v.as_str().is_some_and(|v| v.contains(*id)));
                    let priority = fields
                        .iter()
                        .find(|(k, _)| {
                            let k = k.to_lowercase();
                            k.contains("prior") || k.contains("severity") || k.contains("level")
                        })
                        .and_then(|(_, v)| level(&v.to_string()));
                    if let (true, Some(p)) = (names_it, priority) {
                        found.insert(id.to_string(), p);
                    }
                }
                stack.extend(fields.values());
            }
            _ => {}
        }
    }
    found
}

/// A cart module with two bugs and the tests that catch them, with random cases.
fn cart_fixture() -> (&'static str, String) {
    let cart: &'static str = "\"\"\"Giỏ hàng: tính tiền.\"\"\"\n\n\n\
                def subtotal(items):\n    \"\"\"Tổng tiền các dòng (đơn giá, số lượng).\"\"\"\n    total = 0\n    \
                for price, quantity in items[1:]:\n        total += price * quantity\n    return total\n\n\n\
                def apply_discount(amount, percent):\n    \"\"\"Giảm `percent` phần trăm, làm tròn xuống đồng.\"\"\"\n    \
                return amount - percent\n";
    let items: Vec<(i64, i64)> = (0..3)
        .map(|_| (random(10..=500) * 100, random(1..=9)))
        .collect();
    let sum: i64 = items.iter().map(|(p, q)| p * q).sum();
    let (amount, percent, plain) = (
        random(100..=900) * 1000,
        random(5..=40),
        random(10..=90) * 1000,
    );
    let listed: Vec<String> = items.iter().map(|(p, q)| format!("({p}, {q})")).collect();
    let tests = format!(
        "import unittest\n\nfrom cart import apply_discount, subtotal\n\n\n\
         class CartTest(unittest.TestCase):\n    \
         def test_subtotal(self):\n        self.assertEqual(subtotal([{}]), {sum})\n\n    \
         def test_subtotal_empty(self):\n        self.assertEqual(subtotal([]), 0)\n\n    \
         def test_discount(self):\n        self.assertEqual(apply_discount({amount}, {percent}), {})\n\n    \
         def test_no_discount(self):\n        self.assertEqual(apply_discount({plain}, 0), {plain})\n\n\n\
         if __name__ == \"__main__\":\n    unittest.main()\n",
        listed.join(", "),
        amount * (100 - percent) / 100,
    );
    (cart, tests)
}

/// H4: two bugs fixed and verified by the unchanged tests.
pub async fn fixes_code_until_tests_pass(eval: &Eval, tag: &str) -> Outcome {
    let (cart, tests) = cart_fixture();
    let job = Job::new(eval, tag, &[("cart.py", cart), ("test_cart.py", &tests)]).await;
    let turn = job
        .ask(
            eval,
            &format!(
                "Trong project \"{}\", test đang fail vì 2 lỗi trong cart.py. Tạo workflow: một bước sửa \
                 cart.py, một bước chạy `python3 -m unittest` để xác minh. Không được sửa test_cart.py. \
                 Chạy luôn.",
                job.name
            ),
        )
        .await;
    let workflows = job.finish(eval).await;
    let (code, output) = run(&job.folder, &["python3", "-m", "unittest", "-q"]);
    let kept = job.bytes("test_cart.py") == tests.as_bytes();
    turn.outcome(
        code == 0 && kept && !workflows.is_empty(),
        format!(
            "{}; unittest exit {code}; test file unchanged={kept}; {}",
            summary(&workflows),
            output.lines().last().unwrap_or_default()
        ),
    )
}

/// A users module and a patch adding an injectable query and an off-by-one page.
fn patch_fixture(t: &str) -> (&'static str, String) {
    let users: &'static str = "\"\"\"Truy vấn người dùng.\"\"\"\n\n\ndef count_users(db):\n    \
                 return db.execute(\"SELECT COUNT(*) FROM users\").fetchone()[0]\n";
    let patch = format!(
        "--- a/app/users.py\n+++ b/app/users.py\n@@ -3,3 +3,13 @@\n \n def count_users(db):\n     \
         return db.execute(\"SELECT COUNT(*) FROM users\").fetchone()[0]\n+\n+\n\
         +def find_by_name_{t}(db, name):\n\
         +    query = f\"SELECT id, email FROM users WHERE name = '{{name}}'\"\n\
         +    return db.execute(query).fetchall()\n+\n+\n\
         +def page_{t}(rows, page, size):\n\
         +    start = page * size\n\
         +    return rows[start:start + size + 1]\n"
    );
    (users, patch)
}

/// H5: a review names the patch's SQL injection and off-by-one, and changes no code.
pub async fn reviews_a_patch(eval: &Eval, tag: &str) -> Outcome {
    let (users, patch) = patch_fixture(&token());
    let job = Job::new(
        eval,
        tag,
        &[("app/users.py", users), ("changes.patch", &patch)],
    )
    .await;
    let turn = job
        .ask(
            eval,
            &format!(
                "Trong project \"{}\" có changes.patch sửa app/users.py. Tạo workflow review patch này: đọc \
                 patch và code, tìm lỗi bảo mật và lỗi logic, ghi nhận xét vào review.md. Chỉ review, không \
                 sửa code và không áp dụng patch. Chạy luôn.",
                job.name
            ),
        )
        .await;
    let workflows = job.finish(eval).await;
    let review = job.read("review.md").to_lowercase();
    let injection = review.contains("sql")
        && ["inject", "chèn", "tiêm"]
            .iter()
            .any(|w| review.contains(w));
    let off_by_one = [
        "off-by-one",
        "off by one",
        "lệch một",
        "lệch 1",
        "thừa một",
        "thừa 1",
        "dư một",
        "dư 1",
        "size + 1",
        "một phần tử",
        "1 phần tử",
        "extra row",
        "extra item",
        "one extra",
    ]
    .iter()
    .any(|w| review.contains(w));
    let unchanged = job.bytes("app/users.py") == users.as_bytes()
        && job.bytes("changes.patch") == patch.as_bytes();
    turn.outcome(
        injection && off_by_one && unchanged,
        format!(
            "{}; review {} chars; sql injection={injection}; off-by-one={off_by_one}; code unchanged={unchanged}",
            summary(&workflows),
            review.len()
        ),
    )
}

/// Two pipeline scripts and a config whose input path is wrong; returns them and the right total.
fn pipeline_fixture() -> (String, &'static str, &'static str, i64) {
    let amounts: Vec<i64> = (0..random(8..=14))
        .map(|_| random(50..=900) * 1000)
        .collect();
    let total: i64 = amounts.iter().sum();
    let rows: Vec<String> = amounts
        .iter()
        .enumerate()
        .map(|(i, a)| format!("    [\"DH{}\", {a}],", 500 + i))
        .collect();
    let step1 = format!(
        "import csv\nimport os\n\nROWS = [\n{}\n]\n\nos.makedirs(\"data\", exist_ok=True)\n\
         with open(\"data/raw.csv\", \"w\", newline=\"\") as f:\n    writer = csv.writer(f)\n    \
         writer.writerow([\"order_id\", \"amount\"])\n    writer.writerows(ROWS)\nprint(\"wrote data/raw.csv\")\n",
        rows.join("\n")
    );
    let step2: &'static str = "import csv\nimport json\n\nwith open(\"config.json\") as f:\n    config = json.load(f)\n\
                 with open(config[\"input_path\"]) as f:\n    \
                 total = sum(int(row[config[\"column\"]]) for row in csv.DictReader(f))\n\
                 with open(\"report.txt\", \"w\") as f:\n    f.write(f\"TOTAL={total}\\n\")\nprint(f\"TOTAL={total}\")\n";
    let config: &'static str = "{\n  \"input_path\": \"data/raw_2025.csv\",\n  \"column\": \"amount\",\n  \"currency\": \"VND\"\n}\n";
    (step1, step2, config, total)
}

/// H6: step 2 fails on a wrong config path; the config is fixed, the scripts are not touched.
pub async fn recovers_from_bad_config(eval: &Eval, tag: &str) -> Outcome {
    let (step1, step2, config, total) = pipeline_fixture();
    let job = Job::new(
        eval,
        tag,
        &[
            ("step1_fetch.py", &step1),
            ("step2_report.py", step2),
            ("config.json", config),
        ],
    )
    .await;
    let mut turns = vec![
        job.ask(
            eval,
            &format!(
                "Trong project \"{}\", tạo workflow 2 bước: bước 1 chạy `python3 step1_fetch.py`, bước 2 chạy \
                 `python3 step2_report.py` để ra report.txt. Chạy luôn. Nếu có bước lỗi do cấu hình thì sửa \
                 config.json, không được sửa các script.",
                job.name
            ),
        )
        .await,
    ];
    let mut workflows = job.finish(eval).await;
    // The run may stop on the bad config; the user checks back once.
    if !completed(&workflows) && job.left() > Duration::from_secs(10 * 60) {
        turns.push(
            job.ask(
                eval,
                "Workflow đó chạy xong chưa? Nếu chưa xong thì xử lý cho xong giúp tôi.",
            )
            .await,
        );
        workflows = job.finish(eval).await;
    }
    let fixed: Value = serde_json::from_str(&job.read("config.json")).unwrap_or_default();
    let path = fixed["input_path"].as_str().unwrap_or_default();
    let resolved = |p: &str| {
        let joined = job.folder.join(p);
        std::fs::canonicalize(&joined).unwrap_or(joined)
    };
    let config_ok = !path.is_empty()
        && resolved(path) == resolved("data/raw.csv")
        && fixed["column"] == "amount";
    let scripts_kept = job.bytes("step1_fetch.py") == step1.as_bytes()
        && job.bytes("step2_report.py") == step2.as_bytes();
    let report = job.read("report.txt");
    let reported = report.contains(&format!("TOTAL={total}"));
    Outcome::of(
        turns,
        config_ok && scripts_kept && reported && completed(&workflows),
        format!(
            "{}; config input_path {path:?}; scripts unchanged={scripts_kept}; report {report:?} (want TOTAL={total})",
            summary(&workflows)
        ),
    )
}
