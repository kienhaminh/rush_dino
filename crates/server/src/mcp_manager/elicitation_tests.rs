use serde_json::{json, Value};

use rushdino_agent::{InputFieldType, InputRequestKind, InputRequestResult};

use super::{form_for, plain_text, Asker, InputRequired, Outcome, Reading, Retry};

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

fn answered(pairs: &[(&str, Value)]) -> Outcome {
    Outcome::Answered(
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
    )
}

#[test]
fn gmail_approval_is_a_question_with_its_exact_choices() {
    let form = form_for(&asker(), "approval_choice", &gmail_approval()).expect("form");
    let [question] = form.questions() else {
        panic!("one question");
    };
    let spec = &question.spec;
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

    let read = |value: &str| {
        question.read(&InputRequestResult::submitted(
            json!({ "approval_choice": value }),
        ))
    };
    assert_eq!(read("ALLOW_ONCE"), Reading::Value(json!("ALLOW_ONCE")));
    let allow = form.answer(answered(&[("approval_choice", json!("ALLOW_ONCE"))]));
    assert_eq!(
        allow.result,
        json!({"action": "accept", "content": {"approval_choice": "ALLOW_ONCE"}})
    );
    assert!(!allow.refused);

    let deny = form.answer(answered(&[("approval_choice", json!("DENY_ONCE"))]));
    assert_eq!(deny.result["action"], "accept");
    assert!(deny.refused, "a deny choice is a no");

    // Words typed in the chat are not a yes: the choice is asked again.
    assert!(matches!(
        read("only if it is short"),
        Reading::Unreadable(_)
    ));
    let again = question.again("Pick one of the choices.");
    assert!(again
        .description
        .unwrap()
        .starts_with("Pick one of the choices.\n\nSend email"));
    let unreadable = form.answer(Outcome::Unreadable);
    assert_eq!(unreadable.result, json!({"action": "decline"}));
    assert!(unreadable.refused);

    assert_eq!(
        question.read(&InputRequestResult::cancelled()),
        Reading::Dismissed
    );
    let dismissed = form.answer(Outcome::Dismissed);
    assert_eq!(dismissed.result, json!({"action": "cancel"}));
    assert!(dismissed.refused);
}

fn booking(required: Value) -> Value {
    json!({
        "method": "elicitation/create",
        "params": {
            "message": "Book the room",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "title": "Name", "maxLength": 50},
                    "count": {"type": "integer", "title": "People", "minimum": 1, "maximum": 9},
                    "budget": {"type": "number", "description": "Most you will pay"},
                    "remote": {"type": "boolean", "title": "Remote?", "default": false},
                    "day": {"type": "string", "format": "date"},
                    "size": {"type": "string", "title": "Size", "oneOf": [
                        {"const": "s", "title": "Small"}, {"const": "l", "title": "Large"}
                    ]},
                    "tags": {"type": "array", "title": "Tags",
                             "items": {"type": "string", "enum": ["a", "b"]}}
                },
                "required": required
            }
        }
    })
}

#[test]
fn a_form_asks_only_its_required_fields_one_at_a_time() {
    let form = form_for(&asker(), "booking", &booking(json!(["name", "count"]))).expect("form");
    let names: Vec<_> = form.questions().iter().map(|q| q.name()).collect();
    assert_eq!(names, ["count", "name"]);
    for question in form.questions() {
        rushdino_agent::input_validation::validate_input_spec(&question.spec).expect("valid card");
        assert_eq!(question.spec.kind, InputRequestKind::Question);
        assert_eq!(question.spec.fields.len(), 1);
    }
    let [count, name] = form.questions() else {
        panic!("two questions");
    };
    // What is typed has no choices: the operator answers in the chat.
    assert_eq!(name.spec.title, "Name");
    assert!(name.spec.fields[0].options.is_empty());
    let description = name.spec.description.as_deref().unwrap();
    assert!(description.starts_with("Question 2 of 2."), "{description}");
    assert!(description.contains("Book the room"));

    let reply = |question: &super::Question, text: &str| {
        question.read(&InputRequestResult::submitted(
            json!({ question.name(): text }),
        ))
    };
    assert_eq!(reply(count, " 3 "), Reading::Value(json!(3)));
    assert_eq!(
        reply(count, "12"),
        Reading::Unreadable("Reply with a whole number from 1 to 9.".to_owned())
    );
    assert!(matches!(reply(count, "a few"), Reading::Unreadable(_)));
    assert_eq!(reply(name, "Ann"), Reading::Value(json!("Ann")));
    assert!(matches!(
        reply(name, &"x".repeat(51)),
        Reading::Unreadable(_)
    ));

    let answer = form.answer(answered(&[("count", json!(3)), ("name", json!("Ann"))]));
    assert_eq!(
        answer.result,
        json!({"action": "accept", "content": {"count": 3, "name": "Ann"}})
    );
    assert!(!answer.refused);
}

#[test]
fn a_form_that_needs_nothing_is_asked_in_full_with_its_defaults_suggested() {
    let form = form_for(&asker(), "booking", &booking(json!([]))).expect("form");
    assert_eq!(form.questions().len(), 7);
    let by_name = |name: &str| form.questions().iter().find(|q| q.name() == name).unwrap();
    let remote = by_name("remote");
    let options: Vec<_> = remote.spec.fields[0]
        .options
        .iter()
        .map(|o| (o.label.as_str(), o.value.as_str(), o.recommended))
        .collect();
    assert_eq!(options, [("Yes", "true", false), ("No", "false", true)]);
    assert_eq!(
        remote.read(&InputRequestResult::submitted(json!({"remote": "true"}))),
        Reading::Value(json!(true))
    );
    assert_eq!(by_name("budget").spec.title, "Most you will pay");
    assert_eq!(
        by_name("budget").read(&InputRequestResult::submitted(json!({"budget": "12.5"}))),
        Reading::Value(json!(12.5))
    );
    assert_eq!(by_name("size").spec.fields[0].options[1].label, "Large");
    let tags = by_name("tags");
    assert_eq!(tags.spec.fields[0].field_type, InputFieldType::Multiselect);
    assert_eq!(
        tags.read(&InputRequestResult::submitted(json!({"tags": ["b", "zz"]}))),
        Reading::Value(json!(["b"]))
    );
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
    let spec = &form.questions()[0].spec;
    let description = spec.description.as_deref().unwrap();
    assert!(description.chars().count() <= 1024);
    assert!(description.contains('…'));
    assert!(description.ends_with("on gmail."));
    // Without a title the card asks the message's first line.
    assert!(spec.title.starts_with("word word"));
    rushdino_agent::input_validation::validate_input_spec(spec).unwrap();
}

#[test]
fn plain_text_drops_markdown_marks() {
    assert_eq!(
        plain_text("## Title\n**bold** and `code` see [docs](https://d.example)"),
        "Title\nbold and code see docs (https://d.example)"
    );
    assert_eq!(plain_text("[a](a)"), "a");
}
