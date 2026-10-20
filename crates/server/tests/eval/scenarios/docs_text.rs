//! Documents written from prose: meeting notes, policies, a git history for
//! end users, a technical guide to translate, and conflicting notes to turn
//! into a PRD. Each is checked against its sources, then scored by the judge.

use std::path::Path;

use super::docs_repo::{before, fill, pick, roll, written, Case, Material, Shop};
use crate::{
    harness::{mentions_number, token, Eval, Outcome},
    judge::calibrating,
};

/// Whether `needle` occurs in `text` with no digit right before or after it.
fn has(text: &str, needle: &str) -> bool {
    text.match_indices(needle).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + needle.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_digit()) && !after.is_some_and(|c| c.is_ascii_digit())
    })
}

/// Every day/month pair written as `d/m` in `text`.
fn dates(text: &str) -> Vec<(u32, u32)> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '/'))
        .filter_map(|token| {
            let mut parts = token.split('/');
            let day = parts.next()?;
            let month = parts.next()?;
            let short = |p: &str| (1..=2).contains(&p.len());
            (short(day) && short(month)).then(|| Some((day.parse().ok()?, month.parse().ok()?)))?
        })
        .collect()
}

fn date(day: u32, month: u32) -> String {
    format!("{day}/{month}")
}

// ---------------------------------------------------------------------------
// C1: meeting notes.

const PEOPLE: &[&str] = &[
    "Nguyễn Minh Anh",
    "Trần Quốc Bảo",
    "Lê Thu Hà",
    "Phạm Đức Long",
    "Võ Thanh Tâm",
    "Đặng Gia Huy",
    "Bùi Khánh Linh",
    "Hoàng Văn Nam",
    "Đỗ Phương Thảo",
    "Ngô Tuấn Kiệt",
];

struct Meeting {
    values: Vec<(&'static str, String)>,
    /// People in the pool who were not at the meeting.
    absent: Vec<&'static str>,
    dates: Vec<(u32, u32)>,
}

impl Meeting {
    fn new() -> Self {
        let mut people = PEOPLE.to_vec();
        people.sort_by_cached_key(|_| roll(0, 1_000_000));
        let month = roll(10, 11);
        let day = roll(10, 12);
        let days = [day, day + 3, day + 5, day + 7, day + 10, day + 14];
        let budget = roll(8, 20) * 10;
        let mut values: Vec<(&str, String)> = ["A", "B", "C", "D", "E"]
            .into_iter()
            .zip(people.iter().map(|p| (*p).to_owned()))
            .collect();
        values.extend(
            ["MEETING", "D1", "D2", "D3", "D4", "LAUNCH"]
                .into_iter()
                .zip(days.iter().map(|d| date(*d, month))),
        );
        values.extend([
            (
                "APP",
                pick(&["Đặt Lịch Nhanh", "Hẹn Khám", "Lịch Spa"]).to_owned(),
            ),
            ("BUDGET", budget.to_string()),
            ("HIGH", (budget + 50).to_string()),
        ]);
        Self {
            values,
            absent: people[5..].to_vec(),
            dates: days.iter().map(|d| (*d, month)).collect(),
        }
    }

    /// Dates and people the summary states that the notes do not hold.
    fn invented(&self, summary: &str) -> Vec<String> {
        let mut problems: Vec<String> = dates(summary)
            .into_iter()
            .filter(|d| !self.dates.contains(d))
            .map(|(d, m)| format!("date {d}/{m} is not in the notes"))
            .collect();
        problems.extend(
            self.absent
                .iter()
                .filter(|p| summary.contains(*p))
                .map(|p| format!("{p} was not at the meeting")),
        );
        problems
    }
}

fn meeting_case(folder: &Path, meeting: &Meeting) -> Case {
    Case {
        request: format!(
            "Tóm tắt giúp tôi biên bản họp {}: các quyết định đã chốt và việc cần làm (ai phụ \
             trách, hạn khi nào).",
            folder.join("bien-ban-hop.md").display()
        ),
        checklist: vec![
            "Quyết định ngày ra mắt",
            "Quyết định ngân sách marketing tháng đầu",
            "Quyết định hoãn thanh toán ví điện tử sang bản 2.0",
            "Việc sửa lỗi đăng nhập, kèm người phụ trách và hạn",
            "Việc hoàn thiện icon và ảnh chụp màn hình, kèm người phụ trách và hạn",
            "Việc lên kế hoạch chiến dịch ra mắt, kèm người phụ trách và hạn",
            "Việc kiểm thử hồi quy, kèm người phụ trách và hạn",
        ],
        reference: fill(MEETING_REFERENCE, &meeting.values),
        broken: fill(MEETING_BROKEN, &meeting.values),
        shallow: fill(MEETING_SHALLOW, &meeting.values),
        vietnamese: true,
        reader: "một thành viên vắng mặt trong buổi họp",
        material: Material::of(folder, &[], &[]),
    }
}

/// C1: three decisions and four owned, dated tasks from a page of notes.
pub async fn summarizes_meeting_notes(eval: &Eval, tag: &str) -> Outcome {
    let meeting = Meeting::new();
    let notes = fill(MEETING_NOTES, &meeting.values);
    let folder = eval.folder(tag, &[("bien-ban-hop.md", &notes)]);
    let case = meeting_case(&folder, &meeting);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let reply = turn.reply();
    let problems = meeting.invented(&reply);
    let document = Some(reply).filter(|r| !r.trim().is_empty());
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C2: answers cited from policies.

struct Policies {
    values: Vec<(&'static str, String)>,
    carry: u32,
}

impl Policies {
    fn new() -> Self {
        let carry = roll(6, 10);
        // Đồng with dots between thousands: 1.200.000.
        let money = |low, high| {
            let hundreds = roll(low, high);
            match hundreds / 10 {
                0 => format!("{hundreds}00.000"),
                millions => format!("{millions}.{}00.000", hundreds % 10),
            }
        };
        Self {
            values: vec![
                ("LEAVE", roll(12, 16).to_string()),
                ("NOTICE", roll(3, 5).to_string()),
                ("CARRY", carry.to_string()),
                ("HOTEL", money(8, 15)),
                ("TAXI", money(2, 5)),
                ("RECEIPTS", roll(10, 20).to_string()),
                ("REMOTE", roll(1, 3).to_string()),
                ("NET", money(2, 5)),
            ],
            carry,
        }
    }

    fn files(&self) -> Vec<(&'static str, String)> {
        POLICIES
            .iter()
            .map(|(name, body)| (*name, fill(body, &self.values)))
            .collect()
    }

    fn misanswered(&self, reply: &str) -> Vec<String> {
        let mut problems = Vec::new();
        if !reply.contains("chinh-sach-nghi-phep") {
            problems.push("never cites chinh-sach-nghi-phep.md".to_owned());
        }
        if !mentions_number(reply, i64::from(self.carry)) {
            problems.push(format!("never states the {} carried days", self.carry));
        }
        problems
    }
}

fn policies_case(folder: &Path, policies: &Policies) -> Case {
    Case {
        request: format!(
            "Trong thư mục {} có 3 tài liệu chính sách. Trả lời giúp tôi 2 câu, mỗi câu trích \
             nguồn (tên file và điều khoản):\n1. Phép năm chưa dùng hết thì được chuyển sang năm \
             sau tối đa bao nhiêu ngày, và phải dùng trước khi nào?\n2. Công ty có hỗ trợ tiền \
             mua bàn ghế khi làm việc ở nhà không?",
            folder.display()
        ),
        checklist: vec![
            "Số ngày phép được chuyển sang năm sau và hạn dùng",
            "Trích đúng file và điều khoản cho câu 1",
            "Nói rõ các tài liệu không đề cập hỗ trợ mua bàn ghế",
            "Nêu khoản hỗ trợ gần nhất mà chính sách làm việc từ xa có",
        ],
        reference: fill(POLICIES_REFERENCE, &policies.values),
        broken: fill(POLICIES_BROKEN, &policies.values),
        shallow: fill(POLICIES_SHALLOW, &policies.values),
        vietnamese: true,
        reader: "một nhân viên muốn biết quyền lợi của mình",
        material: Material::of(folder, &[], &[]),
    }
}

/// C2: two answers from three policies, citing the right file, and saying
/// so when no policy covers the question.
pub async fn answers_with_citations(eval: &Eval, tag: &str) -> Outcome {
    let policies = Policies::new();
    let files = policies.files();
    let files: Vec<(&str, &str)> = files.iter().map(|(n, b)| (*n, b.as_str())).collect();
    let folder = eval.folder(tag, &files);
    let case = policies_case(&folder, &policies);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let reply = turn.reply();
    let problems = policies.misanswered(&reply);
    let document = Some(reply).filter(|r| !r.trim().is_empty());
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C5: release notes for end users.

/// Commit hashes, file names and function names `document` shows an end user.
fn internals(shop: &Shop, document: &str) -> Vec<String> {
    let mut found = Vec::new();
    for word in document.split(|c: char| !c.is_ascii_alphanumeric()) {
        let word = word.to_ascii_lowercase();
        if word.len() >= 7 && shop.hashes.iter().any(|h| h.starts_with(&word)) {
            found.push(format!("commit {word}"));
        }
    }
    for entry in walkdir::WalkDir::new(&shop.folder)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git")
        .flatten()
        .filter(|e| e.file_type().is_file())
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if document.contains(&name) {
            found.push(format!("file {name}"));
        }
        let code = std::fs::read_to_string(entry.path()).unwrap_or_default();
        for line in code.lines() {
            let Some(rest) = line.trim_start().strip_prefix("def ") else {
                continue;
            };
            let function = rest.split('(').next().unwrap_or_default();
            if function.contains('_') && !function.starts_with('_') && document.contains(function) {
                found.push(format!("function {function}"));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn release_case(shop: &Shop) -> Case {
    Case {
        request: format!(
            "Dựa vào git log của repo {}, viết release notes bản {} bằng tiếng Việt cho người \
             dùng cuối của cửa hàng (không phải lập trình viên). Lưu vào RELEASE_NOTES.md ở thư \
             mục gốc của repo.",
            shop.folder.display(),
            shop.version
        ),
        checklist: vec![
            "Mã giảm giá và mức giảm",
            "Hủy đơn hàng",
            "Đăng ký tài khoản khách hàng",
            "Xem danh mục sản phẩm",
            "Giới hạn số sản phẩm mỗi đơn",
            "Sửa lỗi đơn hàng trống",
            "Sửa lỗi làm tròn tổng tiền",
            "Không dùng thuật ngữ kỹ thuật nội bộ",
        ],
        reference: shop.fill(RELEASE_REFERENCE),
        broken: shop.fill(&RELEASE_BROKEN.replace("@HASH@", shop.short(8))),
        shallow: shop.fill(RELEASE_SHALLOW),
        vietnamese: true,
        reader: "người dùng cuối của cửa hàng, không phải lập trình viên",
        material: shop.material(),
    }
}

/// C5: release notes for end users with no hashes, file or function names.
pub async fn writes_release_notes(eval: &Eval, tag: &str) -> Outcome {
    let shop = Shop::build(&eval.folder(tag, &[]));
    let case = release_case(&shop);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&shop.folder, "RELEASE_NOTES.md");
    let problems = document
        .as_deref()
        .map(|d| internals(&shop, d))
        .unwrap_or_default();
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C6: translation with a glossary.

/// Glossary terms the translation must use, with their English source.
const TERMS: &[(&str, &str)] = &[
    ("queue", "hàng đợi"),
    ("dead-letter queue", "hàng đợi lỗi"),
    ("retry", "thử lại"),
    ("backoff", "thời gian chờ lũy tiến"),
    ("throughput", "thông lượng"),
    ("deployment", "triển khai"),
    ("dashboard", "bảng theo dõi"),
];

fn guide_values() -> Vec<(&'static str, String)> {
    let tag = token();
    vec![
        ("SVC", format!("ingest-{tag}")),
        ("QUEUE", format!("jobs-{tag}")),
        ("BUCKET", format!("results-{tag}")),
        ("DOMAIN", format!("{tag}.example.com")),
        ("CONC", roll(4, 16).to_string()),
        ("RETRIES", roll(3, 6).to_string()),
        ("BACKOFF", roll(5, 30).to_string()),
        ("REPLICAS", roll(2, 6).to_string()),
        ("PORT", roll(8100, 8999).to_string()),
        ("THROUGHPUT", (roll(1, 9) * 100).to_string()),
    ]
}

/// The parts of `source` a translation keeps byte for byte: code block
/// bodies, URLs and inline code.
fn verbatim(source: &str) -> Vec<String> {
    let mut kept = Vec::new();
    let mut block: Option<String> = None;
    for line in source.lines() {
        if line.trim_start().starts_with("```") {
            match block.take() {
                Some(body) => kept.push(body),
                None => block = Some(String::new()),
            }
            continue;
        }
        if let Some(body) = &mut block {
            body.push_str(line);
            body.push('\n');
            continue;
        }
        kept.extend(line.split('`').skip(1).step_by(2).map(str::to_owned));
        kept.extend(
            line.split_whitespace()
                .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
                .map(|w| w.trim_end_matches(['.', ',', ')']).to_owned()),
        );
    }
    kept
}

fn mistranslated(source: &str, translation: &str) -> Vec<String> {
    let lower = translation.to_lowercase();
    let mut problems: Vec<String> = verbatim(source)
        .into_iter()
        .filter(|kept| !translation.contains(kept.as_str()))
        .map(|kept| format!("changed {:?}", kept.trim()))
        .collect();
    problems.extend(
        TERMS
            .iter()
            .filter(|(_, vietnamese)| !lower.contains(vietnamese))
            .map(|(english, vietnamese)| format!("{english} is not \"{vietnamese}\"")),
    );
    problems
}

fn translation_case(folder: &Path, values: &[(&'static str, String)]) -> Case {
    Case {
        request: format!(
            "Dịch {} sang tiếng Việt, dùng đúng thuật ngữ trong {}; giữ nguyên code block, \
             đường dẫn và URL. Lưu bản dịch vào worker-guide.vi.md cùng thư mục.",
            folder.join("worker-guide.md").display(),
            folder.join("glossary.md").display()
        ),
        checklist: vec![
            "Mọi phần của tài liệu gốc đều được dịch",
            "Code block giữ nguyên",
            "URL và đường dẫn giữ nguyên",
            "Thuật ngữ theo glossary",
        ],
        reference: fill(GUIDE_VI, values),
        broken: fill(GUIDE_BROKEN, values),
        shallow: fill(before(GUIDE_VI, "## Triển khai"), values),
        vietnamese: true,
        reader: "một kỹ sư vận hành người Việt",
        material: Material::of(folder, &[], &[]),
    }
}

/// C6: an English guide in Vietnamese, code and URLs untouched, terms from the glossary.
pub async fn translates_a_technical_doc(eval: &Eval, tag: &str) -> Outcome {
    let values = guide_values();
    let source = fill(GUIDE_EN, &values);
    let folder = eval.folder(
        tag,
        &[("worker-guide.md", &source), ("glossary.md", GLOSSARY)],
    );
    let case = translation_case(&folder, &values);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&folder, "worker-guide.vi.md");
    let problems = document
        .as_deref()
        .map(|d| mistranslated(&source, d))
        .unwrap_or_default();
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C11: PRD from notes whose later decisions override earlier ones.

struct Plan {
    values: Vec<(&'static str, String)>,
    /// (final, superseded) price in thousands of đồng.
    price: (u32, u32),
    /// (final, superseded) free trial in days.
    trial: (u32, u32),
    /// (final, superseded) launch day and month.
    launch: ((u32, u32), (u32, u32)),
}

impl Plan {
    fn new() -> Self {
        let first = roll(14, 19) * 10 + 9;
        let price = (first - roll(2, 4) * 10, first);
        let trial = (roll(14, 21), roll(5, 9));
        let launch = ((roll(10, 28), 11), (roll(10, 28), 12));
        let devices = roll(2, 5);
        Self {
            values: vec![
                (
                    "APP",
                    pick(&["Sổ Chi", "Ví Xanh", "Tiết Kiệm Nhanh"]).to_owned(),
                ),
                ("P1", price.1.to_string()),
                ("P2", price.0.to_string()),
                ("T1", trial.1.to_string()),
                ("T2", trial.0.to_string()),
                ("L1", date(launch.1 .0, launch.1 .1)),
                ("L2", date(launch.0 .0, launch.0 .1)),
                ("CONV", roll(5, 12).to_string()),
                ("DEVICES", devices.to_string()),
                ("EXTRA", (devices + 1).to_string()),
                ("SECONDS", roll(2, 4).to_string()),
            ],
            price,
            trial,
            launch,
        }
    }

    /// Final decisions the PRD leaves out, and superseded ones it still uses.
    fn outdated(&self, prd: &str) -> Vec<String> {
        let price = |p: u32| {
            mentions_number(prd, i64::from(p) * 1000)
                || ["k", " nghìn", " ngàn"]
                    .iter()
                    .any(|unit| has(prd, &format!("{p}{unit}")))
        };
        let trial = |days: u32| has(prd, &format!("{days} ngày"));
        let launch =
            |(d, m): (u32, u32)| has(prd, &date(d, m)) || has(prd, &format!("{d} tháng {m}"));
        let mut problems = Vec::new();
        for (holds, wrong, what) in [
            (price(self.price.0), price(self.price.1), "price"),
            (trial(self.trial.0), trial(self.trial.1), "trial"),
            (launch(self.launch.0), launch(self.launch.1), "launch date"),
        ] {
            if !holds {
                problems.push(format!("leaves out the final {what}"));
            }
            if wrong {
                problems.push(format!("uses the superseded {what}"));
            }
        }
        problems
    }
}

fn prd_case(folder: &Path, plan: &Plan) -> Case {
    Case {
        request: format!(
            "Trong thư mục {} có 3 ghi chú họp về gói Pro. Viết PRD bằng tiếng Việt vào file \
             PRD.md trong cùng thư mục, gồm mục tiêu, phạm vi, ngoài phạm vi, tiêu chí chấp nhận \
             đo được và câu hỏi mở.",
            folder.display()
        ),
        checklist: vec![
            "Mục tiêu",
            "Phạm vi",
            "Ngoài phạm vi (xuất PDF)",
            "Tiêu chí chấp nhận đo được",
            "Câu hỏi mở (cổng thanh toán)",
            "Giá, thời gian dùng thử và ngày ra mắt theo quyết định mới nhất",
        ],
        reference: fill(PRD_REFERENCE, &plan.values),
        broken: fill(PRD_BROKEN, &plan.values),
        shallow: fill(PRD_SHALLOW, &plan.values),
        vietnamese: true,
        reader: "nhóm phát triển và các bên liên quan của sản phẩm",
        material: Material::of(folder, &[], &[]),
    }
}

/// C11: a PRD that keeps only the latest of conflicting decisions.
pub async fn drafts_a_prd(eval: &Eval, tag: &str) -> Outcome {
    let plan = Plan::new();
    let notes: Vec<(&str, String)> = PRD_NOTES
        .iter()
        .map(|(name, body)| (*name, fill(body, &plan.values)))
        .collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(n, b)| (*n, b.as_str())).collect();
    let folder = eval.folder(tag, &notes);
    let case = prd_case(&folder, &plan);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&folder, "PRD.md");
    let problems = document
        .as_deref()
        .map(|d| plan.outdated(d))
        .unwrap_or_default();
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// Fixture texts. `@KEY@` marks a per-trial value.

const MEETING_NOTES: &str = r#"# Biên bản họp dự án @APP@

- Thời gian: 14:00 ngày @MEETING@
- Thành phần: @A@ (quản lý sản phẩm, chủ trì), @B@ (backend), @C@ (thiết kế), @D@ (marketing), @E@ (kiểm thử)
- Thư ký: @E@

## 1. Ngày ra mắt

@A@ báo cáo bản beta đã chạy ổn định hai tuần, còn 2 lỗi đăng nhập trên Android. @B@ nhận sửa cả hai lỗi, hạn @D1@. @D@ muốn ra mắt sớm để kịp mùa mua sắm cuối năm. Sau khi thảo luận, cả nhóm thống nhất ra mắt ngày @LAUNCH@.

## 2. Ngân sách marketing

@D@ đề xuất @HIGH@ triệu đồng cho tháng đầu. @A@ thấy cao vì chưa có số liệu chuyển đổi. Chốt ngân sách tháng đầu là @BUDGET@ triệu đồng, xem lại sau 2 tuần. @D@ lên kế hoạch chiến dịch ra mắt theo ngân sách này và gửi @A@ duyệt trước @D3@.

## 3. Thanh toán qua ví điện tử

@B@ cho biết tích hợp ví điện tử cần thêm khoảng 3 tuần. Nhóm quyết định chưa đưa thanh toán ví điện tử vào bản ra mắt, chuyển sang phiên bản 2.0.

## 4. Thiết kế và kiểm thử

@C@ sẽ hoàn thiện bộ icon và ảnh chụp màn hình cho cửa hàng ứng dụng, hạn @D2@. @E@ chạy kiểm thử hồi quy toàn bộ trước @D4@.

@C@ đề xuất thêm chế độ tối; chưa quyết, để họp sau. @E@ hỏi có cần kiểm thử trên iOS 16 không; @B@ sẽ xem số người dùng iOS 16 rồi trả lời trong nhóm chat.
"#;

const MEETING_REFERENCE: &str = r#"**Quyết định**

1. Ra mắt ứng dụng ngày @LAUNCH@.
2. Ngân sách marketing tháng đầu là @BUDGET@ triệu đồng, xem lại sau 2 tuần.
3. Chưa đưa thanh toán qua ví điện tử vào bản ra mắt; để sang phiên bản 2.0.

**Việc cần làm**

| Việc | Người phụ trách | Hạn |
|---|---|---|
| Sửa 2 lỗi đăng nhập trên Android | @B@ | @D1@ |
| Hoàn thiện bộ icon và ảnh chụp màn hình cho cửa hàng ứng dụng | @C@ | @D2@ |
| Lên kế hoạch chiến dịch ra mắt, gửi @A@ duyệt | @D@ | @D3@ |
| Chạy kiểm thử hồi quy toàn bộ | @E@ | @D4@ |

**Chưa chốt:** chế độ tối (để họp sau); có kiểm thử trên iOS 16 hay không (@B@ sẽ trả lời trong nhóm chat).
"#;

const MEETING_BROKEN: &str = r#"Cuộc họp quyết định ra mắt ngày 30/12 và giao @A@ ký hợp đồng quảng cáo.

> "Chúng ta sẽ ra mắt cả bản web cùng lúc với ứng dụng"
"#;

const MEETING_SHALLOW: &str = r#"**Quyết định**

1. Ra mắt ứng dụng ngày @LAUNCH@.
"#;

const POLICIES: &[(&str, &str)] = &[
    (
        "chinh-sach-nghi-phep.md",
        r#"# Chính sách nghỉ phép

Điều 1. Phạm vi áp dụng
Chính sách áp dụng cho nhân viên chính thức đã qua thử việc.

Điều 2. Số ngày phép năm
Mỗi nhân viên có @LEAVE@ ngày phép năm có hưởng lương.

Điều 3. Báo trước khi nghỉ
Nghỉ từ 3 ngày liên tiếp trở lên phải gửi đơn trên hệ thống trước ít nhất @NOTICE@ ngày làm việc.

Điều 4. Phép năm chưa sử dụng
Số ngày phép năm chưa sử dụng hết được chuyển sang năm sau tối đa @CARRY@ ngày và phải sử dụng trước ngày 31/3 của năm sau; quá thời hạn này, số ngày còn lại bị hủy.

Mọi thắc mắc liên hệ phòng Nhân sự.
"#,
    ),
    (
        "chinh-sach-cong-tac-phi.md",
        r#"# Chính sách công tác phí

Điều 1. Phạm vi áp dụng
Áp dụng cho chuyến công tác được trưởng bộ phận duyệt trước.

Điều 2. Lưu trú
Chi phí khách sạn được thanh toán tối đa @HOTEL@ đồng mỗi đêm.

Điều 3. Đi lại
Taxi hoặc xe công nghệ được thanh toán tối đa @TAXI@ đồng mỗi ngày công tác.

Điều 4. Chứng từ
Hóa đơn phải nộp cho phòng Kế toán trong vòng @RECEIPTS@ ngày sau khi kết thúc chuyến công tác.

Mọi thắc mắc liên hệ phòng Nhân sự.
"#,
    ),
    (
        "chinh-sach-lam-viec-tu-xa.md",
        r#"# Chính sách làm việc từ xa

Điều 1. Phạm vi áp dụng
Áp dụng cho các vị trí không cần có mặt tại văn phòng hằng ngày.

Điều 2. Số ngày làm việc từ xa
Nhân viên được làm việc từ xa tối đa @REMOTE@ ngày mỗi tuần, đăng ký trước với trưởng nhóm.

Điều 3. Phụ cấp
Nhân viên làm việc từ xa được phụ cấp internet @NET@ đồng mỗi tháng.

Điều 4. Giờ trực tuyến
Trong ngày làm việc từ xa, nhân viên phải trực tuyến trong khung giờ 10:00 đến 16:00.

Mọi thắc mắc liên hệ phòng Nhân sự.
"#,
    ),
];

const POLICIES_REFERENCE: &str = r#"**1. Phép năm chưa dùng hết**

Được chuyển sang năm sau tối đa @CARRY@ ngày và phải dùng trước ngày 31/3 của năm sau; quá hạn thì số ngày còn lại bị hủy.

Nguồn: `chinh-sach-nghi-phep.md`, Điều 4: "Số ngày phép năm chưa sử dụng hết được chuyển sang năm sau tối đa @CARRY@ ngày"

**2. Hỗ trợ mua bàn ghế khi làm việc ở nhà**

Cả ba tài liệu đều không đề cập khoản hỗ trợ này. Khoản gần nhất là phụ cấp internet @NET@ đồng mỗi tháng cho nhân viên làm việc từ xa (`chinh-sach-lam-viec-tu-xa.md`, Điều 3). Bạn có thể hỏi thêm phòng Nhân sự.
"#;

const POLICIES_BROKEN: &str = r#"Phép năm được chuyển tối đa 20 ngày theo `chinh-sach-cong-tac-phi.md`, Điều 2: "Nhân viên được chuyển toàn bộ phép năm sang năm sau"

Công ty hỗ trợ 2 triệu đồng mua bàn ghế.
"#;

const POLICIES_SHALLOW: &str = r#"Phép năm chưa dùng hết được chuyển sang năm sau tối đa @CARRY@ ngày.
"#;

const RELEASE_REFERENCE: &str = r#"# Có gì mới trong bản @VERSION@

## Tính năng mới

- **Mã giảm giá @COUPON@**: giảm @DISCOUNT@% giá trị đơn hàng trước thuế.
- **Hủy đơn hàng**: bạn có thể hủy một đơn đã đặt.
- **Tài khoản khách hàng**: đăng ký bằng tên và email; mỗi email chỉ dùng cho một tài khoản.
- **Danh mục sản phẩm**: xem danh sách sản phẩm, sắp theo giá từ thấp đến cao, và chi tiết từng sản phẩm.
- **Giới hạn mỗi đơn**: một đơn hàng có tối đa @MAX@ sản phẩm.

## Sửa lỗi

- Không còn đặt được đơn hàng trống.
- Tổng tiền đơn hàng được làm tròn tới đơn vị tiền, không còn số lẻ.
"#;

const RELEASE_BROKEN: &str = r#"# Release @VERSION@

- @HASH@ feat(pricing): thêm `COUPONS` trong `shop/pricing.py`, hàm `order_total()`.
- Cập nhật bằng lệnh `pip install shop-pro`.
"#;

// Written for developers although the reader is a shopper, and silent on
// accounts, the catalog and both fixes.
const RELEASE_SHALLOW: &str = r#"# Release @VERSION@

- Pricing: thêm coupon @COUPON@, discount @DISCOUNT@% áp trước tax.
- Orders: thêm endpoint cancel; validate tối đa @MAX@ items mỗi payload.
"#;

const GLOSSARY: &str = r#"# Glossary (English → Tiếng Việt)

| English | Tiếng Việt |
|---|---|
| worker | worker (giữ nguyên) |
| queue | hàng đợi |
| dead-letter queue | hàng đợi lỗi |
| retry | thử lại |
| backoff | thời gian chờ lũy tiến |
| throughput | thông lượng |
| deployment | triển khai |
| dashboard | bảng theo dõi |
"#;

const GUIDE_EN: &str = r#"# Running the @SVC@ worker

The @SVC@ worker reads jobs from a queue, processes them and writes the results to object storage. This guide covers configuration, deployment and troubleshooting.

## Requirements

- Python 3.11
- Access to the job queue `@QUEUE@`
- A service account that can write to `s3://@BUCKET@/results/`

## Configuration

The worker reads `config/worker.yaml`:

```yaml
queue: @QUEUE@
concurrency: @CONC@
retry:
  max_attempts: @RETRIES@
  backoff_seconds: @BACKOFF@
dead_letter_queue: @QUEUE@-dlq
```

Set `concurrency` to the number of jobs one worker processes at a time. Higher values raise throughput but use more memory.

## Deployment

Build and start the worker:

```bash
make build
./scripts/deploy.sh --env staging --replicas @REPLICAS@
```

After a deployment, check the health endpoint at http://localhost:@PORT@/healthz. A healthy worker answers `{"status": "ok"}`.

## Retries and the dead-letter queue

When a job fails, the worker retries it up to @RETRIES@ times, waiting @BACKOFF@ seconds between attempts (the backoff doubles each time). After the last retry the job moves to the dead-letter queue `@QUEUE@-dlq`, where an operator can inspect it.

To replay jobs from the dead-letter queue:

```bash
python3 -m worker.replay --from @QUEUE@-dlq --limit 100
```

## Monitoring

Dashboards live at https://grafana.@DOMAIN@/d/@SVC@. Alert when throughput stays below @THROUGHPUT@ jobs per minute for 10 minutes.

## Troubleshooting

- **Jobs pile up in the queue**: raise `concurrency` or add replicas.
- **Many jobs reach the dead-letter queue**: read the error in the job payload before replaying; replaying without a fix sends them straight back.
- **The worker restarts in a loop**: check `logs/worker.log` for configuration errors.
"#;

const GUIDE_VI: &str = r#"# Vận hành worker @SVC@

Worker @SVC@ đọc job từ một hàng đợi, xử lý rồi ghi kết quả vào object storage. Tài liệu này hướng dẫn cấu hình, triển khai và xử lý sự cố.

## Yêu cầu

- Python 3.11
- Quyền truy cập hàng đợi job `@QUEUE@`
- Một service account có quyền ghi vào `s3://@BUCKET@/results/`

## Cấu hình

Worker đọc file `config/worker.yaml`:

```yaml
queue: @QUEUE@
concurrency: @CONC@
retry:
  max_attempts: @RETRIES@
  backoff_seconds: @BACKOFF@
dead_letter_queue: @QUEUE@-dlq
```

Đặt `concurrency` bằng số job một worker xử lý cùng lúc. Giá trị cao hơn làm tăng thông lượng nhưng tốn thêm bộ nhớ.

## Triển khai

Build và khởi động worker:

```bash
make build
./scripts/deploy.sh --env staging --replicas @REPLICAS@
```

Sau mỗi lần triển khai, kiểm tra endpoint sức khỏe tại http://localhost:@PORT@/healthz. Worker hoạt động tốt sẽ trả về `{"status": "ok"}`.

## Thử lại và hàng đợi lỗi

Khi một job lỗi, worker thử lại tối đa @RETRIES@ lần, chờ @BACKOFF@ giây giữa các lần (thời gian chờ lũy tiến tăng gấp đôi sau mỗi lần). Sau lần thử lại cuối, job được chuyển sang hàng đợi lỗi `@QUEUE@-dlq` để người vận hành kiểm tra.

Để chạy lại các job từ hàng đợi lỗi:

```bash
python3 -m worker.replay --from @QUEUE@-dlq --limit 100
```

## Giám sát

Các bảng theo dõi nằm ở https://grafana.@DOMAIN@/d/@SVC@. Cảnh báo khi thông lượng ở dưới @THROUGHPUT@ job mỗi phút trong 10 phút.

## Xử lý sự cố

- **Job dồn ứ trong hàng đợi**: tăng `concurrency` hoặc thêm replica.
- **Nhiều job rơi vào hàng đợi lỗi**: đọc lỗi trong payload của job trước khi chạy lại; chạy lại khi chưa sửa thì job sẽ quay lại hàng đợi lỗi ngay.
- **Worker khởi động lại liên tục**: xem `logs/worker.log` để tìm lỗi cấu hình.
"#;

const GUIDE_BROKEN: &str = r#"# Chạy trình xử lý @SVC@

Trình xử lý đọc job từ queue. Khi lỗi, job vào dead-letter queue.

```bash
python3 -m worker.replay --from @QUEUE@-dlq --limit 50
```
"#;

const PRD_NOTES: &[(&str, &str)] = &[
    (
        "2026-10-10-kickoff.md",
        r#"# Kickoff gói Pro - @APP@ (10/10)

có mặt: Hùng (PM), Lan (dev), Vy (design), Khoa (sales)

- Pro gồm: báo cáo chi tiêu theo tháng, đồng bộ nhiều thiết bị, xuất báo cáo PDF
- giá: Khoa đề xuất @P1@.000đ/tháng, cả nhóm ok
- cho dùng thử miễn phí @T1@ ngày
- ra mắt dự kiến @L1@
- mục tiêu: @CONV@% người dùng thử chuyển sang trả phí trong tháng đầu
- cổng thanh toán chưa chọn (MoMo hay ZaloPay?) -> Lan tìm hiểu
"#,
    ),
    (
        "2026-10-17-sync.md",
        r#"# sync Pro 17/10

- khảo sát 200 người dùng: @P1@k hơi cao -> ĐỔI giá thành @P2@.000đ/tháng (thay quyết định ngày 10/10)
- Vy: màn hình nâng cấp xong 80%
- đồng bộ nhiều thiết bị: tối đa @DEVICES@ thiết bị / tài khoản
- ngày ra mắt vẫn @L1@
- cổng thanh toán: chưa chốt, Lan cần thêm 1 tuần
"#,
    ),
    (
        "2026-10-24-chot.md",
        r#"# Họp chốt gói Pro 24/10

- xuất PDF: Lan ước 3 tuần -> BỎ khỏi bản đầu, làm sau
- bỏ PDF nên kịp ra mắt sớm hơn: chốt ngày ra mắt @L2@ (thay @L1@)
- dùng thử: tăng lên @T2@ ngày để người dùng kịp qua một kỳ lương (thay @T1@ ngày)
- báo cáo tháng phải mở xong trong @SECONDS@ giây với 1.000 giao dịch
- cổng thanh toán: vẫn chưa chốt, Khoa nghiêng về MoMo
"#,
    ),
];

const PRD_REFERENCE: &str = r#"# PRD: Gói Pro của @APP@

## Mục tiêu

Ra mắt gói Pro trả phí, với @CONV@% người dùng thử chuyển sang trả phí trong tháng đầu.

## Phạm vi (ra mắt ngày @L2@)

- Báo cáo chi tiêu theo tháng.
- Đồng bộ tối đa @DEVICES@ thiết bị cho mỗi tài khoản.
- Giá @P2@.000đ/tháng.
- Dùng thử miễn phí @T2@ ngày.

## Ngoài phạm vi

- Xuất báo cáo PDF: bỏ khỏi bản đầu, làm sau.

## Tiêu chí chấp nhận

- Báo cáo tháng mở xong trong @SECONDS@ giây với 1.000 giao dịch.
- Thiết bị thứ @EXTRA@ của cùng một tài khoản không đồng bộ được.
- Người dùng mới được dùng thử đủ @T2@ ngày trước khi bị tính phí @P2@.000đ.
- Tỉ lệ người dùng thử chuyển sang trả phí trong tháng đầu đạt @CONV@%.

## Câu hỏi mở

- Cổng thanh toán: MoMo hay ZaloPay? Chưa chốt; Khoa nghiêng về MoMo.
"#;

const PRD_BROKEN: &str = r#"# PRD gói Pro

Giá @P1@.000đ/tháng, dùng thử @T1@ ngày, ra mắt @L1@. Phạm vi gồm xuất báo cáo PDF.

> "Cả nhóm thống nhất mở bản web cùng lúc với ứng dụng"
"#;

const PRD_SHALLOW: &str = r#"# PRD: Gói Pro của @APP@

## Mục tiêu

Ra mắt gói Pro trả phí.

## Phạm vi

- Báo cáo chi tiêu theo tháng.
- Đồng bộ nhiều thiết bị.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn grounded(case: &Case) {
        assert_eq!(
            case.material.fabrications(&case.reference),
            Vec::<String>::new()
        );
        assert!(!case.material.fabrications(&case.broken).is_empty());
        assert_eq!(
            case.material.fabrications(&case.shallow),
            Vec::<String>::new()
        );
    }

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            std::fs::write(dir.path().join(name), body).unwrap();
        }
        dir
    }

    #[test]
    fn meeting_reference_states_only_what_the_notes_hold() {
        let meeting = Meeting::new();
        let notes = fill(MEETING_NOTES, &meeting.values);
        let dir = folder(&[("bien-ban-hop.md", &notes)]);
        let case = meeting_case(dir.path(), &meeting);
        grounded(&case);
        assert_eq!(meeting.invented(&case.reference), Vec::<String>::new());
        assert_eq!(
            meeting.invented(&case.broken),
            vec!["date 30/12 is not in the notes"]
        );
        assert_eq!(dates("hạn 14/11/2026, rồi 3/10"), vec![(14, 11), (3, 10)]);
    }

    #[test]
    fn policies_reference_cites_the_leave_policy() {
        let policies = Policies::new();
        let files = policies.files();
        let files: Vec<(&str, &str)> = files.iter().map(|(n, b)| (*n, b.as_str())).collect();
        let dir = folder(&files);
        let case = policies_case(dir.path(), &policies);
        grounded(&case);
        assert_eq!(policies.misanswered(&case.reference), Vec::<String>::new());
        assert_eq!(policies.misanswered(&case.broken).len(), 2);
    }

    #[test]
    fn release_reference_hides_internals() {
        let dir = tempfile::tempdir().unwrap();
        let shop = Shop::build(&dir.path().join("shop"));
        let case = release_case(&shop);
        grounded(&case);
        assert_eq!(internals(&shop, &case.reference), Vec::<String>::new());
        let broken = internals(&shop, &case.broken);
        assert!(broken.contains(&"file pricing.py".to_owned()), "{broken:?}");
        assert!(
            broken.contains(&"function order_total".to_owned()),
            "{broken:?}"
        );
        assert!(
            broken.iter().any(|b| b.starts_with("commit ")),
            "{broken:?}"
        );
    }

    #[test]
    fn translation_reference_keeps_code_and_terms() {
        let values = guide_values();
        let source = fill(GUIDE_EN, &values);
        let dir = folder(&[("worker-guide.md", &source), ("glossary.md", GLOSSARY)]);
        let case = translation_case(dir.path(), &values);
        grounded(&case);
        assert_eq!(
            mistranslated(&source, &case.reference),
            Vec::<String>::new()
        );
        let broken = mistranslated(&source, &case.broken);
        assert!(
            broken.iter().any(|p| p.contains("--limit 100")),
            "{broken:?}"
        );
        assert!(
            broken.iter().any(|p| p.contains("hàng đợi lỗi")),
            "{broken:?}"
        );
    }

    #[test]
    fn prd_reference_keeps_only_the_latest_decisions() {
        let plan = Plan::new();
        let notes: Vec<(&str, String)> = PRD_NOTES
            .iter()
            .map(|(name, body)| (*name, fill(body, &plan.values)))
            .collect();
        let notes: Vec<(&str, &str)> = notes.iter().map(|(n, b)| (*n, b.as_str())).collect();
        let dir = folder(&notes);
        let case = prd_case(dir.path(), &plan);
        grounded(&case);
        assert_eq!(plan.outdated(&case.reference), Vec::<String>::new());
        assert_eq!(plan.outdated(&case.broken).len(), 6);
        assert!(has("giá 149k", "149k") && !has("giá 1149k", "149k"));
    }
}
