use serde_json::{json, Value};

use crate::{
    input_validation::{validate_input_spec, validate_input_values},
    InputFieldCondition, InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind,
    InputRequestSpec,
};

fn field(name: &str, field_type: InputFieldType, required: bool) -> InputFieldSpec {
    InputFieldSpec {
        name: name.to_owned(),
        label: name.to_owned(),
        description: None,
        field_type,
        required,
        placeholder: None,
        default_value: None,
        min: None,
        max: None,
        min_length: None,
        max_length: None,
        options: Vec::new(),
        section: None,
        visible_when: None,
    }
}

fn spec(fields: Vec<InputFieldSpec>) -> InputRequestSpec {
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Form,
        title: "Details".to_owned(),
        description: None,
        submit_label: None,
        cancel_label: None,
        fields,
        sections: Vec::new(),
    }
}

#[test]
fn legacy_serialized_specs_default_version_and_columns() {
    let decoded: InputRequestSpec = serde_json::from_value(json!({
        "kind": "question",
        "title": "Continue?",
        "fields": [{"name": "answer", "label": "Answer", "type": "boolean"}]
    }))
    .expect("legacy input specs should still deserialize");

    assert_eq!(decoded.version, 1);
    assert_eq!(decoded.columns, 1);
    validate_input_spec(&decoded).expect("legacy input specs should validate");
}

#[test]
fn unsupported_versions_invalid_columns_and_duplicate_names_are_rejected() {
    let mut unsupported = spec(vec![field("answer", InputFieldType::Text, false)]);
    unsupported.version = 2;
    assert!(validate_input_spec(&unsupported)
        .expect_err("unsupported schema version should fail")
        .to_string()
        .contains("unsupported input schema version"));

    let mut invalid_columns = spec(vec![field("answer", InputFieldType::Text, false)]);
    invalid_columns.columns = 3;
    assert!(validate_input_spec(&invalid_columns)
        .expect_err("unsupported column count should fail")
        .to_string()
        .contains("columns must be 1 or 2"));

    let duplicates = spec(vec![
        field("answer", InputFieldType::Text, false),
        field("answer", InputFieldType::Text, false),
    ]);
    assert!(validate_input_spec(&duplicates)
        .expect_err("duplicate field names should fail")
        .to_string()
        .contains("duplicate field name"));

    let mut impossible = field("detail", InputFieldType::Text, false);
    impossible.min_length = Some(4097);
    assert!(validate_input_spec(&spec(vec![impossible]))
        .expect_err("unbounded minLength may not exceed the text cap")
        .to_string()
        .contains("min_length may not exceed"));
}

#[test]
fn sections_and_visibility_must_reference_valid_earlier_fields() {
    let mut first = field("kind", InputFieldType::Select, true);
    first.options = vec![InputFieldOption {
        label: "Other".to_owned(),
        value: "other".to_owned(),
        ..Default::default()
    }];
    let mut later = field("details", InputFieldType::Text, true);
    later.section = Some("missing".to_owned());
    later.visible_when = Some(InputFieldCondition {
        field: "kind".to_owned(),
        equals: json!("other"),
    });
    let mut invalid = spec(vec![first.clone(), later.clone()]);
    assert!(validate_input_spec(&invalid)
        .expect_err("unknown section should fail")
        .to_string()
        .contains("unknown section"));

    later.section = None;
    let mut forward = field("details", InputFieldType::Text, false);
    forward.visible_when = Some(InputFieldCondition {
        field: "kind".to_owned(),
        equals: json!("other"),
    });
    invalid = spec(vec![forward, first]);
    assert!(validate_input_spec(&invalid)
        .expect_err("forward visibility reference should fail")
        .to_string()
        .contains("earlier field"));
}

#[test]
fn hidden_required_fields_are_optional_and_hidden_values_are_rejected() {
    let mut choice = field("kind", InputFieldType::Radio, true);
    choice.options = vec![
        InputFieldOption {
            label: "Standard".to_owned(),
            value: "standard".to_owned(),
            ..Default::default()
        },
        InputFieldOption {
            label: "Other".to_owned(),
            value: "other".to_owned(),
            ..Default::default()
        },
    ];
    let mut detail = field("details", InputFieldType::Text, true);
    detail.visible_when = Some(InputFieldCondition {
        field: "kind".to_owned(),
        equals: json!("other"),
    });
    let input = spec(vec![choice, detail]);

    validate_input_values(&input, &json!({"kind": "other", "details": "custom"}))
        .expect("visible required fields should validate");
    validate_input_values(&input, &json!({"kind": "standard"}))
        .expect("hidden required fields should not be required");
    validate_input_values(&input, &json!({"kind": "standard", "details": "custom"}))
        .expect_err("hidden field values should be rejected");
    validate_input_values(&input, &json!({"kind": "other", "details": ""}))
        .expect_err("required text may not be empty");
    validate_input_values(&input, &json!({"kind": "other"}))
        .expect_err("the visible required field is required");
}

#[test]
fn hidden_values_cannot_drive_later_visibility() {
    let mut parent = field("show_child", InputFieldType::Checkbox, false);
    parent.default_value = Some(json!(false));
    let mut hidden_parent = field("hidden_parent", InputFieldType::Text, false);
    hidden_parent.visible_when = Some(InputFieldCondition {
        field: "show_child".to_owned(),
        equals: json!(true),
    });
    let mut child = field("child", InputFieldType::Text, false);
    child.visible_when = Some(InputFieldCondition {
        field: "hidden_parent".to_owned(),
        equals: json!("yes"),
    });
    let input = spec(vec![parent, hidden_parent, child]);

    validate_input_values(&input, &json!({"show_child": false}))
        .expect("hidden optional fields should be omitted");
    validate_input_values(
        &input,
        &json!({"show_child": false, "hidden_parent": "yes", "child": "value"}),
    )
    .expect_err("submitted hidden values must be rejected");
}

#[test]
fn field_values_enforce_types_choices_numbers_dates_and_required_booleans() {
    let mut radio = field("radio", InputFieldType::Radio, true);
    radio.options = vec![InputFieldOption {
        label: "A".to_owned(),
        value: "a".to_owned(),
        ..Default::default()
    }];
    let mut number = field("count", InputFieldType::Number, true);
    number.min = Some(1);
    number.max = Some(4);
    let boolean = field("confirmed", InputFieldType::Checkbox, true);
    let date = field("date", InputFieldType::Date, true);
    let input = spec(vec![radio, number, boolean, date]);

    validate_input_values(
        &input,
        &json!({"radio": "a", "count": 2, "confirmed": true, "date": "2026-02-28"}),
    )
    .expect("valid typed values should pass");
    for values in [
        json!({"radio": "unknown", "count": 2, "confirmed": true, "date": "2026-02-28"}),
        json!({"radio": "a", "count": "2", "confirmed": true, "date": "2026-02-28"}),
        json!({"radio": "a", "count": 2, "confirmed": false, "date": "2026-02-28"}),
        json!({"radio": "a", "count": 2, "confirmed": true, "date": "2026-02-30"}),
    ] {
        validate_input_values(&input, &values).expect_err("invalid typed values should fail");
    }
}

#[test]
fn defaults_and_condition_values_are_validated_at_admission() {
    let mut choices = field("choices", InputFieldType::Multiselect, true);
    choices.options = vec![
        InputFieldOption {
            label: "One".to_owned(),
            value: "one".to_owned(),
            ..Default::default()
        },
        InputFieldOption {
            label: "Two".to_owned(),
            value: "two".to_owned(),
            ..Default::default()
        },
    ];
    choices.default_value = Some(json!([]));
    validate_input_spec(&spec(vec![choices.clone()]))
        .expect("an unanswered required multiselect may start empty");
    choices.default_value = Some(json!(["one", "one"]));
    let invalid_default = spec(vec![choices.clone()]);
    assert!(validate_input_spec(&invalid_default).is_err());

    choices.default_value = None;
    let mut later = field("detail", InputFieldType::Text, false);
    later.visible_when = Some(InputFieldCondition {
        field: "choices".to_owned(),
        equals: json!(["missing"]),
    });
    let invalid_condition = spec(vec![choices, later]);
    assert!(validate_input_spec(&invalid_condition)
        .expect_err("invalid condition choices should fail")
        .to_string()
        .contains("provided choices"));

    let mut unchecked = field("confirmed", InputFieldType::Checkbox, true);
    unchecked.default_value = Some(json!(false));
    let mut blank = field("detail", InputFieldType::Text, true);
    blank.min_length = Some(2);
    blank.default_value = Some(json!(""));
    validate_input_spec(&spec(vec![unchecked, blank]))
        .expect("required fields may start unanswered");
}

#[test]
fn unknown_fields_and_non_object_values_are_rejected() {
    let input = spec(vec![field("name", InputFieldType::Text, false)]);
    assert!(validate_input_values(&input, &json!({"other": "value"})).is_err());
    let array: Value = json!(["value"]);
    assert!(validate_input_values(&input, &array).is_err());
}

#[test]
fn plain_questions_keep_other_answers_while_forms_enforce_choices() {
    for kind in [
        InputFieldType::Select,
        InputFieldType::Radio,
        InputFieldType::Multiselect,
    ] {
        let mut choice = field("answer", kind.clone(), true);
        choice.options = vec![InputFieldOption {
            label: "Listed".into(),
            value: "listed".into(),
            ..Default::default()
        }];
        let mut question = spec(vec![choice]);
        question.kind = InputRequestKind::Question;
        let preset = if kind == InputFieldType::Multiselect {
            json!(["listed"])
        } else {
            json!("listed")
        };
        validate_input_values(&question, &json!({"answer": preset}))
            .expect("preset choice answers remain supported");
        let answer = if kind == InputFieldType::Multiselect {
            json!(["A typed alternative"])
        } else {
            json!("A typed alternative")
        };
        validate_input_values(&question, &json!({"answer": answer}))
            .expect("native Other answers remain supported");
        question.kind = InputRequestKind::Form;
        assert!(validate_input_values(&question, &json!({"answer": answer})).is_err());
    }
}

#[test]
fn legacy_required_booleans_accept_false_but_require_an_answer() {
    let input = spec(vec![field("enabled", InputFieldType::Boolean, true)]);
    validate_input_values(&input, &json!({"enabled": false}))
        .expect("false is a valid boolean answer");
    assert!(validate_input_values(&input, &json!({})).is_err());
}
