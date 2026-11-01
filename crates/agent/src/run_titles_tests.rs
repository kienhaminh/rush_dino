use super::*;

#[test]
fn clean_title_keeps_one_bounded_line_without_labels_quotes_or_a_closing_period() {
    let long = "Kiểm tra vé ".repeat(20);
    let cases: [(&str, &str, Option<&str>); 4] = [
        (
            "quoted first line with a period",
            "\"Gỡ thư mục khỏi Sanity Demo.\"\nextra",
            Some("Gỡ thư mục khỏi Sanity Demo"),
        ),
        (
            "title label",
            "Title: Tra cứu bản Rust mới nhất",
            Some("Tra cứu bản Rust mới nhất"),
        ),
        ("blank", "  \n  ", None),
        ("empty quotes", "\"\"", None),
    ];
    for (label, raw, expected) in cases {
        assert_eq!(clean_title(raw), expected.map(str::to_owned), "{label}");
    }

    let title = clean_title(&long).expect("long title");
    assert!(
        title.chars().count() <= MAX_TITLE_CHARS + 1,
        "long title: {title}"
    );
    assert!(title.ends_with('…'), "long title: {title}");
}

#[test]
fn title_prompt_includes_the_request_and_bounds_the_reply() {
    let prompt = title_prompt("Tìm bản Bun mới nhất", &"x".repeat(5_000));
    assert!(prompt.contains("Tìm bản Bun mới nhất"));
    assert!(prompt.len() < 3_000);
}
