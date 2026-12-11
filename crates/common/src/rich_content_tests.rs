use super::*;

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
