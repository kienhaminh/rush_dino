use rushdino_common::RichContent;

#[test]
fn fallback_text_keeps_json_verbatim_and_renders_markdown_as_plain_text() {
    let object = r#"{"summary":"- *one*\n- _two_","evidence":["\"quoted\" [link](x)"]}"#;
    let array = "[\"a\\\\b\", \"#heading\"]";
    for (case, input, expected) in [
        (
            "JSON object keeps escapes and markdown characters",
            object.to_owned(),
            object,
        ),
        (
            "JSON array is trimmed but otherwise verbatim",
            format!("  {array}\n"),
            array,
        ),
        (
            "markdown is rendered as plain text",
            "**bold** and \\*escaped\\*".to_owned(),
            "bold and *escaped*",
        ),
    ] {
        assert_eq!(
            RichContent::from_markdown(input).fallback_text,
            expected,
            "{case}"
        );
    }
}

#[test]
fn inline_web_sources_survive_plain_text_delivery() {
    let reply = RichContent::from_markdown(
        "Chi tiết trong [bản **cập nhật**](https://example.org/news).\n\nXem thêm <https://example.org/demo>.",
    );
    assert_eq!(
        reply.fallback_text,
        "Chi tiết trong bản cập nhật (https://example.org/news).\nXem thêm https://example.org/demo."
    );
}

#[test]
fn markdown_round_trip_preserves_formatting_and_space_links() {
    let reply = "**Done**, see [the plan](rushdino://space/a1/plan.md).\n\n\
        ```sql\nselect 1\n```\n\n\
        - [Prices](https://example.org/prices)\n- [Terms](https://example.org/terms_(2026))";
    let content = RichContent::from_markdown(reply);
    assert!(!content.fallback_text.contains("rushdino://"));
    assert_eq!(
        RichContent::from_markdown(content.markdown()).blocks,
        content.blocks
    );
    let kept = content.markdown();
    for part in [
        "**Done**, see [the plan](rushdino://space/a1/plan.md).",
        "```sql\nselect 1\n```",
        "[Prices](https://example.org/prices)",
    ] {
        assert!(kept.contains(part), "{kept}");
    }
}
