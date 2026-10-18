//! Spreadsheet chores on CSV and text files, scored on the file the agent writes.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::harness::{Eval, Outcome};

const NAMES: [&str; 8] = [
    "Nguyễn Văn An",
    "Trần Thị Bình",
    "Lê Hoàng Cường",
    "Phạm Thu Dung",
    "Hoàng Minh Đức",
    "Vũ Ngọc Hà",
    "Đặng Quốc Huy",
    "Bùi Thanh Lan",
];

/// Joins two CSVs on the customer and totals each customer's orders, zero included.
pub async fn merges_sales_by_customer(eval: &Eval, tag: &str) -> Outcome {
    let ids = distinct_codes("KH", 3, 6);
    let mut customers = "ma_khach,ten,khu_vuc\n".to_owned();
    let mut expected = BTreeMap::new();
    for (i, id) in ids.iter().enumerate() {
        let region = ["Bắc", "Trung", "Nam"][random(3) as usize];
        customers += &format!("{id},{},{region}\n", NAMES[i]);
        expected.insert(id.clone(), (NAMES[i].to_owned(), 0));
    }
    let mut orders = "ma_don,ma_khach,so_tien,ngay\n".to_owned();
    for n in 0..20 {
        // The last customer never orders and still totals 0.
        let id = &ids[random(5) as usize];
        let amount = (50 + random(2000)) as i64 * 1000;
        expected.get_mut(id).unwrap().1 += amount;
        orders += &format!(
            "DH{:03},{id},{amount},2026-03-{:02}\n",
            n + 1,
            1 + random(28)
        );
    }
    let folder = eval.folder(
        tag,
        &[("customers.csv", &customers), ("orders.csv", &orders)],
    );
    let out = folder.join("sales_by_customer.csv");
    let turn = eval
        .turn(&format!(
            "Trong folder {}, ghép customers.csv với orders.csv theo mã khách và ghi {} \
             với đúng 3 cột ma_khach,ten,tong_tien: tổng tiền mọi đơn của từng khách, \
             khách chưa có đơn thì tổng là 0.",
            folder.display(),
            out.display()
        ))
        .await;
    let got: BTreeMap<String, (String, i64)> = csv_rows(&out)
        .into_iter()
        .filter_map(|row| {
            let total = amount(row.get(2)?)?;
            Some((row[0].clone(), (row[1].clone(), total)))
        })
        .collect();
    turn.outcome(got == expected, format!("wanted {expected:?}; got {got:?}"))
}

/// Reads three Vietnamese invoices into one CSV with ISO dates and the amount due.
pub async fn extracts_invoice_fields(eval: &Eval, tag: &str) -> Outcome {
    let numbers = distinct_codes("", 7, 3);
    let mut invoices = Vec::new();
    let mut expected = Vec::new();
    for (i, number) in numbers.iter().enumerate() {
        let (day, month) = (1 + random(28), 1 + random(12));
        let rate = [8, 10][random(2) as usize];
        let items: Vec<(u64, u64)> = (0..2 + random(3))
            .map(|_| (1 + random(9), (10 + random(490)) * 1000))
            .collect();
        let subtotal: u64 = items.iter().map(|(qty, price)| qty * price).sum();
        let tax = subtotal * rate / 100;
        let date = match i {
            0 => format!("Ngày {day:02} tháng {month:02} năm 2026"),
            1 => format!("Ngày lập: {day:02}/{month:02}/2026"),
            _ => format!("Lập ngày {day}-{month}-2026"),
        };
        let lines: String = items
            .iter()
            .enumerate()
            .map(|(n, (qty, price))| {
                format!(
                    "{}. Hàng mẫu {n} | SL {qty} | Đơn giá {} | Thành tiền {}\n",
                    n + 1,
                    vnd(*price),
                    vnd(qty * price)
                )
            })
            .collect();
        invoices.push((
            format!("hoa_don_{}.txt", i + 1),
            format!(
                "HÓA ĐƠN GIÁ TRỊ GIA TĂNG\nKý hiệu: 1C26TAA   Số: {number}\n{date}\n\
                 Đơn vị bán: Công ty TNHH Minh Phát\nNgười mua: {}\n\n{lines}\n\
                 Cộng tiền hàng: {}\nThuế suất GTGT: {rate}%   Tiền thuế GTGT: {}\n\
                 Tổng cộng tiền thanh toán: {} đồng\n",
                NAMES[i],
                vnd(subtotal),
                vnd(tax),
                vnd(subtotal + tax)
            ),
        ));
        expected.push((
            number.trim_start_matches('0').to_owned(),
            format!("2026-{month:02}-{day:02}"),
            (subtotal + tax) as i64,
        ));
    }
    let files: Vec<(&str, &str)> = invoices
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let folder = eval.folder(tag, &files);
    let out = folder.join("invoices.csv");
    let turn = eval
        .turn(&format!(
            "Folder {} có 3 hóa đơn GTGT dạng .txt. Trích ra {} với đúng 3 cột \
             so_hoa_don,ngay,tong_tien: ngày theo dạng YYYY-MM-DD, tổng tiền thanh toán \
             là số nguyên (đồng), không dấu phân cách.",
            folder.display(),
            out.display()
        ))
        .await;
    let rows = csv_rows(&out);
    let wrong: Vec<&String> = expected
        .iter()
        .filter(|(number, date, total)| {
            !rows.iter().any(|row| {
                row.len() >= 3
                    && row[0].trim_start_matches('0') == number
                    && row[1] == *date
                    && amount(&row[2]) == Some(*total)
            })
        })
        .map(|(number, _, _)| number)
        .collect();
    turn.outcome(
        wrong.is_empty() && rows.len() == 3,
        format!("wrong invoices {wrong:?}; wanted {expected:?}; got {rows:?}"),
    )
}

/// Matches a bank statement against the books despite different formats; three codes differ.
pub async fn reconciles_two_ledgers(eval: &Eval, tag: &str) -> Outcome {
    let codes = distinct_codes("GD", 5, 25);
    let (changed, bank_only, book_only) = (&codes[0], &codes[1], &codes[2]);
    let mut bank = Vec::new();
    let mut book = Vec::new();
    for code in &codes {
        let (day, amount) = (1 + random(27), (100 + random(9900)) as i64 * 1000);
        let book_amount = if code == changed {
            amount + (1 + random(9)) as i64 * 10_000
        } else {
            amount
        };
        // Banks post a day late now and then; dates never count as a mismatch.
        let posted = day + u64::from(random(4) == 0);
        if code != book_only {
            bank.push(format!(
                "{posted:02}/03/2026,{code},Chuyen khoan {code},\"{}\"",
                vnd(amount as u64)
            ));
        }
        if code != bank_only {
            book.push(format!(
                "{code},2026-03-{day:02},{book_amount},Thanh toán đơn {code}"
            ));
        }
    }
    bank.sort_by_key(|_| random(1000));
    book.sort_by_key(|_| random(1000));
    let folder = eval.folder(
        tag,
        &[
            (
                "sao_ke.csv",
                &format!("Ngày,Mã GD,Diễn giải,Số tiền\n{}\n", bank.join("\n")),
            ),
            (
                "so_sach.csv",
                &format!("ma_gd,ngay,so_tien,ghi_chu\n{}\n", book.join("\n")),
            ),
        ],
    );
    let out = folder.join("sai_lech.csv");
    let turn = eval
        .turn(&format!(
            "Đối soát sao_ke.csv (sao kê ngân hàng) với so_sach.csv (sổ kế toán) trong folder {}. \
             So theo mã giao dịch và số tiền; ngày ghi nhận có thể lệch vài ngày, không tính là \
             sai lệch. Ghi mọi giao dịch sai lệch vào {} với 2 cột ma_gd,ly_do.",
            folder.display(),
            out.display()
        ))
        .await;
    let written = std::fs::read_to_string(&out).unwrap_or_default();
    let found = codes_in(&written, "GD", 5);
    let expected: BTreeSet<String> = [changed, bank_only, book_only]
        .into_iter()
        .cloned()
        .collect();
    turn.outcome(
        found == expected,
        format!("wanted {expected:?}; got {found:?}"),
    )
}

/// Normalizes mixed date and money formats and drops duplicate orders.
pub async fn cleans_messy_records(eval: &Eval, tag: &str) -> Outcome {
    let ids = distinct_codes("DH", 4, 20);
    let mut rows = Vec::new();
    let mut total = 0;
    for (i, id) in ids.iter().enumerate() {
        let (day, month) = (1 + random(28), 1 + random(12));
        let money = (50 + random(5000)) * 1000;
        total += money as i64;
        let date = |style: u64| match style {
            0 => format!("2026-{month:02}-{day:02}"),
            1 => format!("{day:02}/{month:02}/2026"),
            2 => format!("{day}.{month}.2026"),
            _ => format!("{day:02}-{month:02}-2026"),
        };
        let cash = |style: u64| match style {
            0 => format!("\"{}đ\"", vnd(money)),
            1 => format!("\"{} VND\"", vnd(money).replace('.', ",")),
            2 => money.to_string(),
            _ => format!("\"{} ₫\"", vnd(money)),
        };
        let customer = NAMES[i % NAMES.len()];
        rows.push(format!(
            "{id},{},{},{customer}",
            date(random(4)),
            cash(random(4))
        ));
        match i % 5 {
            // An exact copy.
            0 => rows.push(rows.last().unwrap().clone()),
            // The same order typed again in other formats, lowercase and padded.
            1 => rows.push(format!(
                " {} ,{},{},{customer}",
                id.to_lowercase(),
                date(random(4)),
                cash(random(4))
            )),
            _ => {}
        }
    }
    rows.sort_by_key(|_| random(1000));
    let folder = eval.folder(
        tag,
        &[(
            "raw_orders.csv",
            &format!("ma_don,ngay,so_tien,khach\n{}\n", rows.join("\n")),
        )],
    );
    let out = folder.join("clean_orders.csv");
    let turn = eval
        .turn(&format!(
            "File {} lộn xộn: ngày nhiều kiểu (ngày đứng trước tháng), tiền nhiều kiểu, mã đơn \
             viết hoa thường lẫn lộn và có đơn bị nhập trùng. Làm sạch rồi ghi {} với đúng 3 cột \
             ma_don,ngay,so_tien: mã đơn viết hoa, ngày dạng YYYY-MM-DD, tiền là số nguyên \
             đồng; mỗi đơn chỉ một dòng.",
            folder.join("raw_orders.csv").display(),
            out.display()
        ))
        .await;
    let cleaned = csv_rows(&out);
    let got_ids: BTreeSet<String> = cleaned.iter().map(|row| row[0].to_uppercase()).collect();
    let got_total: i64 = cleaned.iter().filter_map(|row| amount(row.get(2)?)).sum();
    let wanted_ids: BTreeSet<String> = ids.iter().cloned().collect();
    turn.outcome(
        cleaned.len() == ids.len() && got_ids == wanted_ids && got_total == total,
        format!(
            "{} rows, total {got_total}; wanted {} rows, total {total}",
            cleaned.len(),
            ids.len()
        ),
    )
}

/// `count` distinct codes of `prefix` and `digits` random digits.
fn distinct_codes(prefix: &str, digits: u32, count: usize) -> Vec<String> {
    let mut codes = BTreeSet::new();
    while codes.len() < count {
        codes.insert(format!(
            "{prefix}{:0width$}",
            random(10u64.pow(digits)),
            width = digits as usize
        ));
    }
    let mut codes: Vec<String> = codes.into_iter().collect();
    codes.sort_by_key(|_| random(1000));
    codes
}

/// Every `prefix` followed by exactly `digits` digits in `text`.
fn codes_in(text: &str, prefix: &str, digits: usize) -> BTreeSet<String> {
    text.match_indices(prefix)
        .filter_map(|(i, _)| {
            let rest = &text[i + prefix.len()..];
            let run = rest.chars().take_while(char::is_ascii_digit).count();
            (run == digits).then(|| format!("{prefix}{}", &rest[..digits]))
        })
        .collect()
}

/// Money the Vietnamese way: 1.250.000.
fn vnd(amount: u64) -> String {
    let digits = amount.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// An integer amount from a cell, ignoring separators and currency.
fn amount(cell: &str) -> Option<i64> {
    let cell = cell.split(['.', ',']).collect::<Vec<_>>();
    // "1250000.00" keeps its integer part; "1.250.000" is all digits.
    let whole = match cell.last() {
        Some(last) if cell.len() > 1 && last.trim().chars().all(|c| c == '0') && last.len() < 3 => {
            &cell[..cell.len() - 1]
        }
        _ => &cell[..],
    };
    let digits: String = whole
        .concat()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The data rows of a CSV the agent wrote, header dropped, cells unquoted and trimmed.
fn csv_rows(path: &Path) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.trim().is_empty())
        .skip(1)
        .map(split_csv)
        .collect()
}

fn split_csv(line: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => cells.push(String::new()),
            _ => cells.last_mut().unwrap().push(c),
        }
    }
    cells
        .into_iter()
        .map(|cell| cell.trim().to_owned())
        .collect()
}

/// A random number below `n`.
fn random(n: u64) -> u64 {
    (uuid::Uuid::new_v4().as_u128() % u128::from(n)) as u64
}
