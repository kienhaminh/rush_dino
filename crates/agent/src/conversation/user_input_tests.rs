use super::*;

#[test]
fn a_long_single_line_question_is_shortened_to_fit_the_title() {
    let prompt = "y".repeat(500);
    let (title, description) = question_title(prompt.clone(), None);
    assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
    assert!(title.ends_with('…'));
    assert_eq!(description.as_deref(), Some(prompt.as_str()));
}

fn ask(value: serde_json::Value) -> Result<InputRequestSpec> {
    prepare_spec(serde_json::from_value(value).expect("the ask should parse"))
}

#[test]
fn an_ask_is_one_choice_question_answered_by_its_labels() {
    let spec = ask(serde_json::json!({
        "prompt": "Which target?",
        "description": "Both build from main.",
        "choices": [
            "Web",
            {"label": "Mobile", "description": "Takes 10 minutes longer", "recommended": true}
        ]
    }))
    .unwrap();

    assert_eq!(spec.kind, InputRequestKind::Question);
    assert_eq!(spec.title, "Which target?");
    assert_eq!(spec.description.as_deref(), Some("Both build from main."));
    let [field] = spec.fields.as_slice() else {
        panic!("one field");
    };
    assert_eq!(field.name, ANSWER_FIELD);
    assert_eq!(field.field_type, InputFieldType::Select);
    assert_eq!(
        field.options,
        vec![
            InputFieldOption::new("Web", "Web"),
            InputFieldOption {
                description: Some("Takes 10 minutes longer".to_owned()),
                recommended: true,
                ..InputFieldOption::new("Mobile", "Mobile")
            },
        ]
    );
}

#[test]
fn multiple_lets_the_user_pick_any() {
    let spec = ask(serde_json::json!({
        "prompt": "Which checks?", "choices": ["Lint", "Tests"], "multiple": true
    }))
    .unwrap();
    assert_eq!(spec.fields[0].field_type, InputFieldType::Multiselect);
}

#[test]
fn an_ask_offers_two_to_six_choices_and_one_recommendation() {
    let one = ask(serde_json::json!({"prompt": "Go?", "choices": ["Yes"]})).unwrap_err();
    assert!(one.to_string().contains("2 to 6 choices"), "{one}");
    let seven = ask(serde_json::json!({
        "prompt": "Pick", "choices": ["a", "b", "c", "d", "e", "f", "g"]
    }))
    .unwrap_err();
    assert!(seven.to_string().contains("2 to 6 choices"), "{seven}");
    let two_picks = ask(serde_json::json!({
        "prompt": "Pick",
        "choices": [{"label": "a", "recommended": true}, {"label": "b", "recommended": true}]
    }))
    .unwrap_err();
    assert!(two_picks.to_string().contains("at most one"), "{two_picks}");
    let same = ask(serde_json::json!({"prompt": "Pick", "choices": ["a", "a"]})).unwrap_err();
    assert!(same.to_string().contains("duplicate"), "{same}");
}

#[test]
fn form_fields_are_no_longer_part_of_an_ask() {
    for old in [
        serde_json::json!({"kind": "form", "title": "Details", "fields": []}),
        serde_json::json!({"prompt": "Name?", "type": "text", "choices": ["a", "b"]}),
    ] {
        assert!(
            serde_json::from_value::<UserInputAsk>(old).is_err(),
            "old keys should be refused"
        );
    }
}
