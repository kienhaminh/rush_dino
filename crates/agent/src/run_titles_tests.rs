use super::*;

#[test]
fn keeps_the_first_line_without_quotes_or_trailing_period() {
    assert_eq!(
        clean_title("\"Gỡ thư mục khỏi Sanity Demo.\"\nextra"),
        Some("Gỡ thư mục khỏi Sanity Demo".to_owned())
    );
    assert_eq!(
        clean_title("Title: Tra cứu bản Rust mới nhất"),
        Some("Tra cứu bản Rust mới nhất".to_owned())
    );
}

#[test]
fn shortens_long_titles_on_a_character_boundary() {
    let title = clean_title(&"Kiểm tra vé ".repeat(20)).unwrap();
    assert!(title.chars().count() <= MAX_TITLE_CHARS + 1);
    assert!(title.ends_with('…'));
}

#[test]
fn rejects_empty_titles() {
    assert_eq!(clean_title("  \n  "), None);
    assert_eq!(clean_title("\"\""), None);
}

#[test]
fn prompt_carries_the_request_and_a_bounded_reply() {
    let prompt = title_prompt("Tìm bản Bun mới nhất", &"x".repeat(5_000));
    assert!(prompt.contains("Tìm bản Bun mới nhất"));
    assert!(prompt.contains("same language as the request"));
    assert!(prompt.len() < 3_000);
}
