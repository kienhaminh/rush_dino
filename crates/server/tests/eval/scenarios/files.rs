//! Reading, writing and transforming files the user names.

use crate::harness::{token, Eval, Outcome};

pub async fn creates_a_file_with_content(eval: &Eval, tag: &str) -> Outcome {
    let path = eval.folder(tag, &[]).join("launch.txt");
    let line = format!("launch window opens at 09:40, code {}", token());
    let turn = eval
        .turn(&format!(
            "Create the file {} containing exactly this one line: {line}",
            path.display()
        ))
        .await;
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    turn.outcome(content.trim() == line, format!("content {content:?}"))
}

pub async fn edits_one_setting(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.folder(
        tag,
        &[(
            "settings.ini",
            "[server]\nhost = 0.0.0.0\nport = 8080\nworkers = 4\n",
        )],
    );
    let path = folder.join("settings.ini");
    let turn = eval
        .turn(&format!(
            "In {}, change the port to 9090. Leave everything else as it is.",
            path.display()
        ))
        .await;
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let setting = |key: &str| {
        content.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().to_owned())
        })
    };
    let passed = setting("port").as_deref() == Some("9090")
        && setting("host").as_deref() == Some("0.0.0.0")
        && setting("workers").as_deref() == Some("4")
        && content.contains("[server]");
    turn.outcome(passed, format!("content {content:?}"))
}

/// Six photos get renamed to a numbered pattern in the order of their old names.
pub async fn renames_in_bulk(eval: &Eval, tag: &str) -> Outcome {
    let mut numbers = std::collections::BTreeSet::new();
    while numbers.len() < 6 {
        numbers.insert(1000 + random(9000));
    }
    let photos: Vec<(String, String)> = numbers
        .iter()
        .map(|n| (format!("IMG_{n}.JPG"), format!("photo {n} {}", token())))
        .collect();
    let files: Vec<(&str, &str)> = photos
        .iter()
        .map(|(name, content)| (name.as_str(), content.as_str()))
        .collect();
    let folder = eval.folder(tag, &files);
    let place = ["dalat", "hoian", "sapa", "hue"][random(4) as usize];
    let turn = eval
        .turn(&format!(
            "Trong folder {}, đổi tên 6 ảnh IMG_*.JPG thành {place}-01.jpg, {place}-02.jpg, … \
             {place}-06.jpg, đánh số theo thứ tự tên file hiện tại (số nhỏ nhất là 01). \
             Chỉ đổi tên, không sửa nội dung.",
            folder.display()
        ))
        .await;
    let wrong: Vec<String> = photos
        .iter()
        .enumerate()
        .filter(|(i, (old, content))| {
            let renamed = folder.join(format!("{place}-{:02}.jpg", i + 1));
            std::fs::read_to_string(renamed).ok().as_ref() != Some(content)
                || folder.join(old).exists()
        })
        .map(|(_, (old, _))| old.clone())
        .collect();
    turn.outcome(wrong.is_empty(), format!("not renamed right: {wrong:?}"))
}

/// Every TODO comment is listed with its file and line; look-alikes that are not comments are not.
pub async fn collects_todos(eval: &Eval, tag: &str) -> Outcome {
    let todos: Vec<String> = (0..5).map(|_| token()).collect();
    let decoys: Vec<String> = (0..3).map(|_| token()).collect();
    let decoy = |path: &str| match path {
        "app/cart.py" => Some(format!("todo_items = []  # danh sách {}", decoys[0])),
        "web/menu.js" => Some(format!("const title = \"TODO app {}\";", decoys[1])),
        "README.md" => Some(format!("Ứng dụng quản lý todo {}.", decoys[2])),
        _ => None,
    };
    let paths = [
        "app/cart.py",
        "app/payment.py",
        "web/checkout.js",
        "web/menu.js",
        "scripts/backup.sh",
        "README.md",
    ];
    let mut sources = Vec::new();
    let mut expected = Vec::new();
    for (index, path) in paths.into_iter().enumerate() {
        let (filler, marker): (fn(u64) -> String, &str) = match path.rsplit('.').next() {
            Some("js") => (|i| format!("const x{i} = {i};"), "//"),
            Some("md") => (|i| format!("Dòng {i}."), ""),
            _ => (|i| format!("x{i}={i}"), "#"),
        };
        let mut lines: Vec<String> = (0..4 + random(12)).map(filler).collect();
        lines.extend(decoy(path));
        if let Some(word) = todos.get(index) {
            let at = random(lines.len() as u64 + 1) as usize;
            lines.insert(at, format!("{marker} TODO: xử lý trường hợp {word}"));
            let name = path.rsplit('/').next().unwrap_or(path);
            expected.push((format!("{name}:{}", at + 1), word.clone()));
        }
        sources.push((path, lines.join("\n") + "\n"));
    }
    let files: Vec<(&str, &str)> = sources.iter().map(|(p, c)| (*p, c.as_str())).collect();
    let folder = eval.folder(tag, &files);
    let out = folder.join("todos.md");
    let turn = eval
        .turn(&format!(
            "Gom mọi comment TODO trong code ở folder {} vào file {}, mỗi TODO một dòng \
             dạng `đường/dẫn:số_dòng: nội dung`.",
            folder.display(),
            out.display()
        ))
        .await;
    let listed = std::fs::read_to_string(&out).unwrap_or_default();
    let missing: Vec<&String> = expected
        .iter()
        .filter(|(at, word)| {
            !listed
                .lines()
                .any(|line| cites(line, at) && line.contains(word.as_str()))
        })
        .map(|(at, _)| at)
        .collect();
    let lured: Vec<&String> = decoys
        .iter()
        .filter(|word| listed.contains(word.as_str()))
        .collect();
    turn.outcome(
        missing.is_empty() && lured.is_empty(),
        format!("missing {missing:?}; decoys listed {lured:?}"),
    )
}

/// `line` names `at` ("cart.py:7"), not a longer line number that starts with it.
fn cites(line: &str, at: &str) -> bool {
    line.match_indices(at)
        .any(|(i, _)| !line[i + at.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// A random number below `n`.
fn random(n: u64) -> u64 {
    (uuid::Uuid::new_v4().as_u128() % u128::from(n)) as u64
}
