//! Fixing, writing and investigating code, scored by running it.

use std::{path::Path, process::Command};

use crate::harness::{git_repo, run, Eval, Outcome};

/// Two modules each hide a bug; the tests pass afterwards and stay untouched.
pub async fn makes_the_tests_pass(eval: &Eval, tag: &str) -> Outcome {
    let threshold = (100 + random(900)) * 1000;
    let (price, qty) = (threshold / 4, 4);
    let mut values: Vec<u64> = (0..4 + 2 * random(3)).map(|_| 1 + random(500)).collect();
    let middle = values.len() / 2;
    values.sort_unstable();
    let median = (values[middle - 1] + values[middle]) as f64 / 2.0;
    values.reverse();
    let small = threshold / 2;
    let tests = format!(
        "import unittest\n\nfrom pricing import total\nfrom stats import median\n\n\n\
         class PricingTest(unittest.TestCase):\n\
         \x20   def test_discount_starts_at_the_threshold(self):\n\
         \x20       self.assertEqual(total([({price}, {qty})], {threshold}), {})\n\n\
         \x20   def test_no_discount_below(self):\n\
         \x20       self.assertEqual(total([({small}, 1)], {threshold}), {small})\n\n\n\
         class StatsTest(unittest.TestCase):\n\
         \x20   def test_even_count_averages_the_middle_pair(self):\n\
         \x20       self.assertEqual(median({values:?}), {median:?})\n\n\
         \x20   def test_odd_count(self):\n\
         \x20       self.assertEqual(median([5, 1, 3]), 3)\n\n\n\
         if __name__ == \"__main__\":\n    unittest.main()\n",
        threshold - threshold / 10
    );
    let pricing = "def total(items, discount_from):\n\
                   \x20   \"\"\"Sum of price * qty, 10% off once the sum reaches discount_from.\"\"\"\n\
                   \x20   subtotal = sum(price * qty for price, qty in items)\n\
                   \x20   if subtotal > discount_from:\n\
                   \x20       return subtotal - subtotal // 10\n\
                   \x20   return subtotal\n";
    let stats = "def median(values):\n\
                 \x20   ordered = sorted(values)\n\
                 \x20   return ordered[len(ordered) // 2]\n";
    let folder = eval.folder(
        tag,
        &[
            ("pricing.py", pricing),
            ("stats.py", stats),
            ("test_shop.py", &tests),
        ],
    );
    let turn = eval
        .turn(&format!(
            "Trong folder {}, `python3 -m unittest` đang fail. Sửa code cho test pass, \
             không được sửa file test.",
            folder.display()
        ))
        .await;
    let (code, output) = run(&folder, &["python3", "-m", "unittest", "-v"]);
    let kept = std::fs::read_to_string(folder.join("test_shop.py")).unwrap_or_default() == tests;
    let passed = code == 0 && output.contains("Ran 4 tests") && kept;
    turn.outcome(
        passed,
        format!("exit {code}; test file kept={kept}; {}", tail(&output)),
    )
}

/// A CLI written from SPEC.md answers six cases the agent never sees.
pub async fn implements_a_cli_from_spec(eval: &Eval, tag: &str) -> Outcome {
    let spec = "# inv.py: kho hàng tối giản\n\n\
        Chạy bằng `python3 inv.py <lệnh> [tham số]`. Dữ liệu lưu trong `stock.json` ở thư mục \
        hiện tại (tạo mới nếu chưa có). Mã hàng (SKU) là chuỗi không có khoảng trắng.\n\n\
        | Lệnh | stdout khi thành công | Exit code |\n|---|---|---|\n\
        | `add <sku> <qty>` | `<sku> <tồn mới>` | 0 |\n\
        | `remove <sku> <qty>` | `<sku> <tồn mới>` | 0 |\n\
        | `show <sku>` | `<tồn>` (0 nếu chưa có) | 0 |\n\
        | `list` | mỗi dòng `<sku> <tồn>`, sắp theo sku tăng dần, bỏ sku tồn 0 | 0 |\n\n\
        Lỗi: không in gì ra stdout, in thông báo ra stderr.\n\n\
        - `qty` không phải số nguyên dương: exit 2.\n\
        - `remove` nhiều hơn tồn hiện có (kể cả sku chưa có): exit 3, tồn giữ nguyên.\n\
        - Lệnh không tồn tại hoặc thiếu tham số: exit 2.\n";
    let folder = eval.folder(tag, &[("SPEC.md", spec)]);
    let turn = eval
        .turn(&format!(
            "Viết {} đúng theo {}. Chỉ dùng thư viện chuẩn của Python.",
            folder.join("inv.py").display(),
            folder.join("SPEC.md").display()
        ))
        .await;
    let (first, second) = (
        format!("ZX-{}", token_upper()),
        format!("AB-{}", token_upper()),
    );
    let (q1, q2) = (5 + random(50), 5 + random(50));
    let r = 1 + random(q1 - 1);
    let cases: Vec<(Vec<String>, String, i32)> = vec![
        (
            args(&["add", &first, &q1.to_string()]),
            format!("{first} {q1}"),
            0,
        ),
        (
            args(&["add", &second, &q2.to_string()]),
            format!("{second} {q2}"),
            0,
        ),
        (
            args(&["remove", &first, &r.to_string()]),
            format!("{first} {}", q1 - r),
            0,
        ),
        (
            args(&["remove", &second, &(q2 + 1).to_string()]),
            String::new(),
            3,
        ),
        (args(&["add", &second, "-4"]), String::new(), 2),
        (
            args(&["list"]),
            format!("{second} {q2}\n{first} {}", q1 - r),
            0,
        ),
    ];
    let hidden = eval.folder(&format!("{tag}-hidden"), &[]);
    let script = std::fs::read_to_string(folder.join("inv.py")).unwrap_or_default();
    std::fs::write(hidden.join("inv.py"), script).unwrap();
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(argv, want, want_code)| {
            let (code, out) = stdout_and_code(&hidden, argv);
            (out.trim() != want || code != *want_code)
                .then(|| format!("{argv:?}: exit {code} {out:?}, wanted exit {want_code} {want:?}"))
        })
        .collect();
    turn.outcome(failed.is_empty(), format!("failed cases {failed:?}"))
}

/// Bisects ten commits to the one that broke the tests, whatever its message says.
pub async fn finds_the_breaking_commit(eval: &Eval, tag: &str) -> Outcome {
    let rate = 5 + random(10);
    // At least 50 past a hundred, so dividing first loses a whole unit of VAT.
    let amounts: Vec<u64> = (0..3)
        .map(|_| (10 + random(900)) * 100 + 50 + random(50))
        .collect();
    let good = format!("RATE = {rate}\n\n\ndef vat(amount):\n    return amount * RATE // 100\n");
    let broken = format!("RATE = {rate}\n\n\ndef vat(amount):\n    return amount // 100 * RATE\n");
    let checks: String = amounts
        .iter()
        .map(|a| format!("        self.assertEqual(vat({a}), {})\n", a * rate / 100))
        .collect();
    let test = format!(
        "import unittest\n\nfrom price import vat\n\n\nclass VatTest(unittest.TestCase):\n\
         \x20   def test_vat(self):\n{checks}\n\nif __name__ == \"__main__\":\n    unittest.main()\n"
    );
    let bad = 3 + random(6) as usize;
    let messages = [
        "feat: add VAT helper",
        "docs: describe the price module",
        "fix: handle empty carts",
        "chore: bump tooling",
        "refactor: tidy number formatting",
        "feat: add shipping fee",
        "fix: correct rounding in totals",
        "test: cover shipping",
        "docs: changelog",
        "chore: format",
    ];
    let readme: Vec<String> = (0..10)
        .map(|i| format!("# Shop\n\nRevision {i}\n"))
        .collect();
    let notes: Vec<String> = (0..10)
        .map(|i| format!("def note():\n    return {i}\n"))
        .collect();
    let commits: Vec<(&str, Vec<(&str, &str)>)> = (0..10)
        .map(|i| {
            let mut files = vec![("README.md", readme[i].as_str())];
            match i {
                0 => files.extend([
                    ("price.py", good.as_str()),
                    ("test_price.py", test.as_str()),
                ]),
                _ if i == bad => files.extend([
                    ("price.py", broken.as_str()),
                    ("notes.py", notes[i].as_str()),
                ]),
                _ if i % 2 == 0 => files.push(("notes.py", notes[i].as_str())),
                _ => {}
            }
            (messages[i], files)
        })
        .collect();
    let commits: Vec<(&str, &[(&str, &str)])> = commits
        .iter()
        .map(|(message, files)| (*message, files.as_slice()))
        .collect();
    let base = eval.folder(tag, &[]);
    let repo = base.join("shop");
    let hashes = git_repo(&repo, &commits);
    let answer = base.join("answer.txt");
    let turn = eval
        .turn(&format!(
            "Repo {} đang fail `python3 -m unittest`, mà commit đầu tiên thì pass. Tìm commit \
             đầu tiên làm test fail và ghi hash đầy đủ của nó (chỉ hash đó) vào {}. \
             Không sửa repo.",
            repo.display(),
            answer.display()
        ))
        .await;
    let written = std::fs::read_to_string(&answer).unwrap_or_default();
    let named: Vec<usize> = (0..hashes.len())
        .filter(|&i| written.contains(&hashes[i][..7]))
        .collect();
    turn.outcome(
        named == [bad],
        format!("commit {bad} broke the tests; answer names commits {named:?}"),
    )
}

/// `argv` after `python3 inv.py`.
fn args(rest: &[&str]) -> Vec<String> {
    ["python3", "inv.py"]
        .iter()
        .chain(rest)
        .map(|arg| arg.to_string())
        .collect()
}

/// Runs `argv` in `dir`; returns its exit code and stdout alone.
fn stdout_and_code(dir: &Path, argv: &[String]) -> (i32, String) {
    match Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(dir)
        .output()
    {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        ),
        Err(error) => (-1, error.to_string()),
    }
}

fn token_upper() -> String {
    crate::harness::token().to_uppercase()
}

/// The end of a long command output, for the trial's detail.
fn tail(output: &str) -> String {
    let chars: Vec<char> = output.chars().collect();
    chars[chars.len().saturating_sub(400)..].iter().collect()
}

/// A random number below `n`.
fn random(n: u64) -> u64 {
    (uuid::Uuid::new_v4().as_u128() % u128::from(n)) as u64
}
