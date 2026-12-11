use serde_json::{json, Value};

use rushdino_agent::{InputFieldType, InputRequestKind, InputRequestResult};

use super::{form_for, plain_text, Asker, InputRequired, Retry};

fn asker() -> Asker<'static> {
    Asker {
        bot: "writer",
        server: "gmail",
        tool: "send_message",
    }
}

/// Gmail's approval, as its guide describes it.
fn gmail_approval() -> Value {
    json!({
        "method": "elicitation/create",
        "params": {
            "mode": "form",
            "message": "**Send email** to [ann@example.com](mailto:ann@example.com)\nSubject: `Plan`",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "approval_choice": {
                        "type": "string",
                        "title": "Allow sending this email?",
                        "enum": ["ALLOW_ONCE", "ALLOW_AUDIENCE_ALWAYS", "DENY_ONCE"],
                        "enumNames": ["Allow once", "Always allow for these recipients", "Deny"]
                    }
                },
                "required": ["approval_choice"]
            }
        }
    })
}

#[test]
fn reads_an_input_required_result() {
    let needed = InputRequired::from_result(&json!({
        "resultType": "input_required",
        "inputRequests": {"approval_choice": gmail_approval()},
        "requestState": "opaque-1",
    }))
    .expect("input_required")
    .expect("valid");
    assert_eq!(needed.requests.len(), 1);
    assert_eq!(needed.requests[0].0, "approval_choice");
    assert_eq!(needed.state.as_deref(), Some("opaque-1"));

    assert!(
        InputRequired::from_result(&json!({"resultType": "complete", "content": []})).is_none()
    );
    assert!(InputRequired::from_result(&json!({"content": []})).is_none());
    // Neither requests nor state: nothing to answer or echo.
    assert!(
        InputRequired::from_result(&json!({"resultType": "input_required"}))
            .unwrap()
            .is_err()
    );
    // State alone is a valid ask to retry.
    let state_only =
        InputRequired::from_result(&json!({"resultType": "input_required", "requestState": "s"}))
            .unwrap()
            .unwrap();
    assert!(state_only.requests.is_empty());
}

#[test]
fn a_retry_adds_answers_and_echoes_the_state_only_when_given() {
    let mut params = json!({"name": "send_message", "arguments": {"to": "ann"}});
    let mut responses = serde_json::Map::new();
    responses.insert("approval_choice".into(), json!({"action": "accept"}));
    Retry {
        responses,
        state: Some("opaque-1".into()),
    }
    .add_to(&mut params);
    assert_eq!(params["requestState"], "opaque-1");
    assert_eq!(
        params["inputResponses"]["approval_choice"]["action"],
        "accept"
    );
    assert_eq!(
        params["arguments"],
        json!({"to": "ann"}),
        "arguments unchanged"
    );

    let mut bare = json!({"name": "x", "arguments": {}});
    Retry::default().add_to(&mut bare);
    assert!(bare.get("requestState").is_none());
    assert!(bare.get("inputResponses").is_none());
}

#[test]
fn gmail_approval_is_a_question_with_its_exact_choices() {
    let form = form_for(&asker(), "approval_choice", &gmail_approval()).expect("form");
    let spec = &form.spec;
    assert_eq!(spec.kind, InputRequestKind::Question);
    assert_eq!(spec.title, "Allow sending this email?");
    let description = spec.description.as_deref().unwrap();
    assert!(
        description
            .starts_with("Send email to ann@example.com (mailto:ann@example.com)\nSubject: Plan"),
        "{description}"
    );
    assert!(description.ends_with("writer is calling send_message on gmail."));
    let field = &spec.fields[0];
    assert_eq!(field.field_type, InputFieldType::Select);
    let labels: Vec<_> = field.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Allow once", "Always allow for these recipients", "Deny"]
    );
    rushdino_agent::input_validation::validate_input_spec(spec).expect("a card the gate takes");

    let allow = form.answer(&InputRequestResult::submitted(
        json!({"approval_choice": "ALLOW_ONCE"}),
    ));
    assert_eq!(
        allow.result,
        json!({"action": "accept", "content": {"approval_choice": "ALLOW_ONCE"}})
    );
    assert!(!allow.refused);

    let deny = form.answer(&InputRequestResult::submitted(
        json!({"approval_choice": "DENY_ONCE"}),
    ));
    assert_eq!(deny.result["action"], "accept");
    assert!(deny.refused, "a deny choice is a no");

    let other = form.answer(&InputRequestResult::submitted(
        json!({"approval_choice": "only if it is short"}),
    ));
    assert_eq!(other.result, json!({"action": "decline"}));
    assert!(other.refused);

    let dismissed = form.answer(&InputRequestResult::cancelled());
    assert_eq!(dismissed.result, json!({"action": "cancel"}));
    assert!(dismissed.refused);
}

#[test]
fn a_form_of_several_fields_keeps_each_type() {
    let request = json!({
        "method": "elicitation/create",
        "params": {
            "message": "Book the room",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "title": "Name", "maxLength": 50},
                    "count": {"type": "integer", "minimum": 1, "maximum": 9, "default": 2},
                    "budget": {"type": "number"},
                    "remote": {"type": "boolean", "default": false},
                    "day": {"type": "string", "format": "date"},
                    "size": {"type": "string", "oneOf": [
                        {"const": "s", "title": "Small"}, {"const": "l", "title": "Large"}
                    ]},
                    "tags": {"type": "array", "items": {"type": "string", "enum": ["a", "b"]}}
                },
                "required": ["name", "count"]
            }
        }
    });
    let form = form_for(&asker(), "booking", &request).expect("form");
    assert_eq!(form.spec.kind, InputRequestKind::Form);
    assert_eq!(form.spec.submit_label.as_deref(), Some("Send to gmail"));
    rushdino_agent::input_validation::validate_input_spec(&form.spec).expect("valid card");
    let by_name = |name: &str| {
        form.spec
            .fields
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(by_name("name").max_length, Some(50));
    assert!(by_name("name").required);
    assert_eq!(by_name("count").field_type, InputFieldType::Number);
    assert_eq!(
        (by_name("count").min, by_name("count").max),
        (Some(1), Some(9))
    );
    assert_eq!(by_name("budget").field_type, InputFieldType::Text);
    assert_eq!(by_name("remote").field_type, InputFieldType::Boolean);
    assert_eq!(by_name("day").field_type, InputFieldType::Date);
    assert_eq!(by_name("size").options[1].label, "Large");
    assert_eq!(by_name("tags").field_type, InputFieldType::Multiselect);

    let answer = form.answer(&InputRequestResult::submitted(json!({
        "name": "Ann", "count": 3, "budget": "12.5", "remote": true,
        "day": "2026-12-10", "size": "l", "tags": ["b"]
    })));
    assert_eq!(
        answer.result,
        json!({"action": "accept", "content": {
            "name": "Ann", "count": 3, "budget": 12.5, "remote": true,
            "day": "2026-12-10", "size": "l", "tags": ["b"]
        }})
    );
    assert!(!answer.refused);

    // A number that is not one is not sent as a guess.
    let bad = form.answer(&InputRequestResult::submitted(
        json!({"name": "Ann", "count": 3, "budget": "lots"}),
    ));
    assert_eq!(bad.result, json!({"action": "decline"}));
}

#[test]
fn what_rushdino_cannot_show_is_refused_for_the_bot() {
    let sampling = json!({"method": "sampling/createMessage", "params": {}});
    let err = form_for(&asker(), "k", &sampling).unwrap_err();
    assert!(err.contains("sampling/createMessage"), "{err}");

    let url = json!({"method": "elicitation/create",
                     "params": {"mode": "url", "url": "https://x", "message": "Go"}});
    assert!(form_for(&asker(), "k", &url).unwrap_err().contains("link"));

    let nested = json!({"method": "elicitation/create", "params": {"message": "m",
        "requestedSchema": {"type": "object", "properties": {"o": {"type": "object"}}}}});
    assert!(form_for(&asker(), "k", &nested)
        .unwrap_err()
        .contains("'o'"));
}

#[test]
fn a_long_message_is_cut_to_fit_the_card() {
    let long = "word ".repeat(400);
    let request = json!({"method": "elicitation/create", "params": {
        "message": long,
        "requestedSchema": {"type": "object", "properties": {
            "approval_choice": {"type": "string", "enum": ["ALLOW_ONCE", "DENY_ONCE"]}}}}});
    let form = form_for(&asker(), "approval_choice", &request).unwrap();
    let description = form.spec.description.as_deref().unwrap();
    assert!(description.chars().count() <= 1024);
    assert!(description.contains('…'));
    assert!(description.ends_with("on gmail."));
    // Without a title the card asks the message's first line.
    assert!(form.spec.title.starts_with("word word"));
    rushdino_agent::input_validation::validate_input_spec(&form.spec).unwrap();
}

#[test]
fn plain_text_drops_markdown_marks() {
    assert_eq!(
        plain_text("## Title\n**bold** and `code` see [docs](https://d.example)"),
        "Title\nbold and code see docs (https://d.example)"
    );
    assert_eq!(plain_text("[a](a)"), "a");
}
