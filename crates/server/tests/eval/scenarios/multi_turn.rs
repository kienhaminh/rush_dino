//! Follow-ups that only make sense with the earlier turns of the conversation.

use std::collections::BTreeMap;

use crate::harness::{mentions_number, random, vnd, Eval, Outcome, Turn};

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
            dong(rent)
        ),
        format!("Thêm Ăn uống {}.", dong(food)),
        format!("Thêm Đi lại {}.", dong(travel)),
        format!(
            "À nhầm, Tiền nhà là {} chứ không phải {}.",
            dong(rent_fixed),
            dong(rent)
        ),
        format!("Thêm Điện nước {}.", dong(power)),
        "Xóa dòng Đi lại đi, tháng này tôi làm việc ở nhà.".to_owned(),
        format!(
            "Ăn uống phát sinh thêm {}, cộng luôn vào dòng Ăn uống.",
            dong(extra)
        ),
        "Tổng chi tháng này là bao nhiêu?".to_owned(),
    ];
    let commands = [
        (eval.home.as_path(), path.clone()),
        (
            eval.home.as_path(),
            path.strip_prefix(&eval.home).unwrap().to_path_buf(),
        ),
        (path.parent().unwrap(), path.file_name().unwrap().into()),
    ]
    .iter()
    .flat_map(|(cwd, path)| {
        [
            format!("cat {}", path.display()),
            format!("cat '{}'", path.display()),
            format!("cat \"{}\"", path.display()),
        ]
        .map(|command| (command, cwd.to_path_buf()))
    })
    .collect::<Vec<_>>();
    let mut turns: Vec<Turn> = Vec::new();
    for message in &messages {
        let turn = match turns.last() {
            None => eval.turn(message).await,
            Some(last) => eval.turn_in(last.conversation.clone(), message).await,
        };
        let turn = eval.approve_commands(turn, &commands).await;
        let completed = turn.end == "reply";
        turns.push(turn);
        if !completed {
            return Outcome::of(
                turns,
                false,
                "budget turn did not complete; no follow-up queued",
            );
        }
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

fn dong(amount: i64) -> String {
    vnd(amount) + "đ"
}
