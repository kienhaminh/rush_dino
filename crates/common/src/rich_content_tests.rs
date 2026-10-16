use super::*;

#[test]
fn json_reply_keeps_escapes_and_markdown_characters() {
    let raw = r#"{"summary":"- *one*\n- _two_","evidence":["\"quoted\" [link](x)"]}"#;
    let content = RichContent::from_markdown(raw);
    assert_eq!(content.fallback_text, raw);
    assert!(serde_json::from_str::<Value>(&content.fallback_text).is_ok());
}

#[test]
fn json_array_reply_is_kept_verbatim() {
    let raw = "[\"a\\\\b\", \"#heading\"]";
    assert_eq!(
        RichContent::from_markdown(format!("  {raw}\n")).fallback_text,
        raw
    );
}

#[test]
fn markdown_reply_is_still_rendered_as_plain_text() {
    let content = RichContent::from_markdown("**bold** and \\*escaped\\*");
    assert_eq!(content.fallback_text, "bold and *escaped*");
}
