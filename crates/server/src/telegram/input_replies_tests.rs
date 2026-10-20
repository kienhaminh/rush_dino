use serde_json::json;

use rushdino_agent::{
    InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind, InputRequestSpec,
};

use super::{question_text, reply_values};

fn field(name: &str, label: &str, field_type: InputFieldType, options: &[&str]) -> InputFieldSpec {
    InputFieldSpec {
        name: name.to_owned(),
        label: label.to_owned(),
        description: None,
        field_type,
        required: true,
        placeholder: None,
        default_value: None,
        min: None,
        max: None,
        min_length: None,
        max_length: None,
        options: options
            .iter()
            .map(|label| InputFieldOption {
                label: (*label).to_owned(),
                value: label.to_lowercase().replace(' ', "_"),
            })
            .collect(),
        section: None,
        visible_when: None,
    }
}

fn spec(title: &str, description: Option<&str>, fields: Vec<InputFieldSpec>) -> InputRequestSpec {
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: if fields.len() == 1 {
            InputRequestKind::Question
        } else {
            InputRequestKind::Form
        },
        title: title.to_owned(),
        description: description.map(ToOwned::to_owned),
        submit_label: None,
        cancel_label: None,
        fields,
        sections: Vec::new(),
    }
}

#[test]
fn a_question_reads_as_the_agents_words_and_numbered_choices() {
    let choice = spec(
        "Where should I commit it?",
        Some("The line is drafted."),
        vec![field(
            "branch",
            "Branch",
            InputFieldType::Select,
            &["New branch", "Main"],
        )],
    );
    assert_eq!(
        question_text(&choice),
        "Where should I commit it?\n\nThe line is drafted.\n\n1. New branch\n2. Main"
    );

    let open = spec(
        "What should the release be called?",
        None,
        vec![field("answer", "Answer", InputFieldType::Text, &[])],
    );
    assert_eq!(question_text(&open), "What should the release be called?");

    let form = spec(
        "Project details",
        None,
        vec![
            field("name", "Name", InputFieldType::Text, &[]),
            field("tier", "Tier", InputFieldType::Radio, &["Free", "Pro"]),
        ],
    );
    assert_eq!(
        question_text(&form),
        "Project details\n\n- Name\n- Tier (Free, Pro)"
    );
}

#[test]
fn a_reply_names_a_choice_by_number_label_or_value_and_otherwise_stays_words() {
    let choice = spec(
        "Allow?",
        None,
        vec![field(
            "decision",
            "Decision",
            InputFieldType::Select,
            &["Allow", "Deny"],
        )],
    );
    assert_eq!(reply_values(&choice, "1"), json!({"decision": "allow"}));
    assert_eq!(
        reply_values(&choice, " deny. "),
        json!({"decision": "deny"})
    );
    assert_eq!(reply_values(&choice, "3"), json!({"decision": "3"}));
    assert_eq!(
        reply_values(&choice, "only on staging"),
        json!({"decision": "only on staging"})
    );

    let many = spec(
        "Which?",
        None,
        vec![field(
            "picks",
            "Picks",
            InputFieldType::Multiselect,
            &["Web", "Mac app"],
        )],
    );
    assert_eq!(
        reply_values(&many, "web, Mac app"),
        json!({"picks": ["web", "mac_app"]})
    );
    assert_eq!(
        reply_values(&many, "web and phone"),
        json!({"picks": "web and phone"})
    );
}

#[test]
fn a_reply_fills_yes_no_numbers_text_and_forms() {
    let flag = spec(
        "Ship it?",
        None,
        vec![field("ship", "Ship", InputFieldType::Boolean, &[])],
    );
    assert_eq!(reply_values(&flag, "Yes!"), json!({"ship": true}));
    assert_eq!(reply_values(&flag, "no"), json!({"ship": false}));
    assert_eq!(
        reply_values(&flag, "after lunch"),
        json!({"ship": "after lunch"})
    );

    let count = spec(
        "How many?",
        None,
        vec![field("count", "Count", InputFieldType::Number, &[])],
    );
    assert_eq!(reply_values(&count, "3"), json!({"count": 3}));
    assert_eq!(reply_values(&count, "a few"), json!({"count": "a few"}));

    let open = spec(
        "Name?",
        None,
        vec![field("answer", "Answer", InputFieldType::Text, &[])],
    );
    assert_eq!(reply_values(&open, " v2.1 \n"), json!({"answer": "v2.1"}));

    let form = spec(
        "Details",
        None,
        vec![
            field("name", "Name", InputFieldType::Text, &[]),
            field("tier", "Tier", InputFieldType::Radio, &["Free", "Pro"]),
        ],
    );
    assert_eq!(
        reply_values(&form, "RushDino, pro"),
        json!({"reply": "RushDino, pro"})
    );
}
