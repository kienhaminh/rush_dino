use super::*;

#[test]
fn extract_main_content_selection_cases() {
    let html = r#"<html><body><nav>Menu</nav><main><h1>Article</h1><p>Content</p></main><footer>Foot</footer></body></html>"#;
    let result = extract_main_content(html);
    assert!(result.contains("<h1>Article</h1>"));
    assert!(result.contains("<p>Content</p>"));
    assert!(!result.contains("Menu"), "nav should be excluded");
    assert!(!result.contains("Foot"), "footer should be excluded");

    let html = r#"<html><body><h1>Title</h1><p>Body content</p></body></html>"#;
    let result = extract_main_content(html);
    assert!(result.contains("<h1>Title</h1>"));
    assert!(result.contains("Body content"));

    let html = "<h1>No body or main</h1><p>Just fragments</p>";
    let result = extract_main_content(html);
    assert_eq!(result, html);

    let html = r#"<HTML><BODY><MAIN class="content"><p>Hello</p></MAIN></BODY></HTML>"#;
    let result = extract_main_content(html);
    assert!(result.contains("<p>Hello</p>"));
    assert!(!result.contains("<BODY>"));
}

#[test]
fn strip_html_removes_script_and_style() {
    let html = "<div><script>alert('x')</script><style>.a{}</style><p>Hello</p></div>";
    let plain = strip_html(html);
    assert!(plain.contains("Hello"));
    assert!(!plain.contains("alert"));
    assert!(!plain.contains(".a{}"));
}

#[test]
fn unicode_case_expanding_chars_do_not_panic_html_extraction() {
    let html = "<html><body>İKẞ<main><p>İKẞ Content</p><script>x</script></main></body></html>";
    let main = extract_main_content(html);
    assert!(main.contains("Content"));
    let plain = strip_html(html);
    assert!(plain.contains("Content"));
}

#[test]
fn only_a_page_longer_than_the_bot_takes_in_is_condensed() {
    let page = "ă".repeat(PLAIN_PAGE_CHARS);
    assert!(!needs_condensing(&page, None));
    assert!(needs_condensing(&format!("{page}."), None));
    assert!(!needs_condensing(&format!("{page}."), Some(50_000)));
    assert!(needs_condensing(&page, Some(5_000)));
}
