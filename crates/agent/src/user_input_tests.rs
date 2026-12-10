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
