use super::*;

#[test]
fn a_long_single_line_question_is_shortened_to_fit_the_title() {
    let prompt = "y".repeat(500);
    let (title, description) = question_title(prompt.clone(), None);
    assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
    assert!(title.ends_with('…'));
    assert_eq!(description.as_deref(), Some(prompt.as_str()));
}

#[test]
fn text_fields_reject_choices() {
    let error = normalize_field(InputFieldDraft {
        name: "summary".to_owned(),
        label: "Summary".to_owned(),
        description: None,
        field_type: InputFieldType::Text,
        required: false,
        placeholder: None,
        default_value: None,
        min: None,
        max: None,
        min_length: None,
        max_length: None,
        choices: vec![ChoiceInput::Value("unexpected".to_owned())],
        section: None,
        visible_when: None,
        secret: None,
    })
    .expect_err("text fields should reject choices");

    assert!(error.to_string().contains("does not support choices"));
}

#[test]
fn asks_take_snake_case_keys_and_the_older_camel_case_ones() {
    for ask in [
        serde_json::json!({
            "kind": "question", "prompt": "Name?", "submit_label": "Save",
            "default_value": "Dino", "max_length": 20
        }),
        serde_json::json!({
            "kind": "question", "prompt": "Name?", "submitLabel": "Save",
            "defaultValue": "Dino", "maxLength": 20
        }),
    ] {
        let ask: UserInputAsk = serde_json::from_value(ask).unwrap();
        assert_eq!(ask.submit_label.as_deref(), Some("Save"));
        assert_eq!(ask.default_value, Some(serde_json::json!("Dino")));
        assert_eq!(ask.max_length, Some(20));
    }
}
