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
fn inline_components_compile_into_ui_blocks_between_markdown() {
    let rich = RichContent::from_markdown(
        "Intro with **bold**.\n\n<State name=\"seats\" value={8} />\n<Metric label=\"Seats\" value={seats} />\n\n```sh\nls\n```",
    );
    rich.validate().unwrap();
    assert!(matches!(
        &rich.blocks[0],
        RichContentBlock::FormattedText { text, format: TextFormat::Markdown } if text == "Intro with **bold**."
    ));
    let RichContentBlock::Ui { ui } = &rich.blocks[1] else {
        panic!("expected a ui block, got {:?}", rich.blocks[1]);
    };
    assert_eq!(ui.fallback_text, "Seats: 8");
    assert!(matches!(&rich.blocks[2], RichContentBlock::CodeBlock { code, .. } if code == "ls"));
    assert_eq!(
        rich.fallback_text,
        "Intro with bold.\n\nSeats: 8\n\n```sh\nls\n```"
    );
}

#[test]
fn a_reply_of_only_state_still_has_fallback_text() {
    let rich = RichContent::from_markdown("<State name=\"a\" value={1} />");
    rich.validate().unwrap();
    assert!(matches!(&rich.blocks[0], RichContentBlock::Ui { .. }));
    assert_eq!(rich.fallback_text, "Interactive view");
}
