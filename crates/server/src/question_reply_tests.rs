use std::time::Duration;

use serde_json::json;

use rushdino_agent::{
    InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
    InputRequestPayload, InputRequestSpec, InputRequestStatus, PausedVerdict, RunPausedMetadata,
};

use super::*;

fn field(field_type: InputFieldType, options: &[(&str, &str)]) -> InputFieldSpec {
    InputFieldSpec {
        name: "answer".to_owned(),
        label: "Answer".to_owned(),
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
            .map(|(label, value)| InputFieldOption::new(*label, *value))
            .collect(),
        section: None,
        visible_when: None,
    }
}

fn spec(field: InputFieldSpec) -> InputRequestSpec {
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: "Which target?".to_owned(),
        description: None,
        submit_label: None,
        cancel_label: None,
        fields: vec![field],
        sections: Vec::new(),
    }
}

fn question(field: InputFieldSpec) -> InputRequest {
    InputRequest {
        computer: None,
        approval: None,
        paused: None,
        request_id: "req-1".to_owned(),
        agent_id: None,
        session_id: "session-1".to_owned(),
        conversation_id: "desktop".to_owned(),
        run_id: Some("run-1".to_owned()),
        payload: InputRequestPayload { spec: spec(field) },
        created_at: "2026-12-21T08:00:00Z".to_owned(),
    }
}

#[test]
fn a_chat_message_names_a_choice_or_answers_in_its_own_words() {
    let web = question(field(
        InputFieldType::Select,
        &[("Web", "web"), ("Mobile app", "mobile")],
    ));
    assert_eq!(
        answer_from_chat(&web, "  \"mobile app\". "),
        Some(json!({"answer": "mobile"}))
    );
    assert_eq!(
        answer_from_chat(&web, "web"),
        Some(json!({"answer": "web"}))
    );
    assert_eq!(
        answer_from_chat(&web, "the one on staging"),
        Some(json!({"answer": "the one on staging"}))
    );
    assert_eq!(answer_from_chat(&web, "   "), None);

    let checks = question(field(
        InputFieldType::Multiselect,
        &[("Lint", "lint"), ("Tests", "tests")],
    ));
    assert_eq!(
        answer_from_chat(&checks, "tests"),
        Some(json!({"answer": ["tests"]}))
    );

    let name = question(field(InputFieldType::Text, &[]));
    assert_eq!(
        answer_from_chat(&name, "Dino Ops"),
        Some(json!({"answer": "Dino Ops"}))
    );
}

#[test]
fn a_paused_run_takes_only_its_own_labels_and_computer_requests_none() {
    let mut paused = question(field(
        InputFieldType::Radio,
        &[("Keep going", "keep_going"), ("Stop here", "stop")],
    ));
    paused.paused = Some(RunPausedMetadata {
        bot_name: "Main".to_owned(),
        routine: None,
        verdict: PausedVerdict::Progressing,
        summary: "Worked through 100 steps.".to_owned(),
        found: None,
        repeated: None,
        steps: 100,
        field_name: "answer".to_owned(),
        keep_going_value: "keep_going".to_owned(),
        stop_value: "stop".to_owned(),
    });
    assert_eq!(
        answer_from_chat(&paused, "Stop here"),
        Some(json!({"answer": "stop"}))
    );
    assert_eq!(answer_from_chat(&paused, "hmm, what did it find?"), None);

    let mut computer = question(field(InputFieldType::Text, &[]));
    computer.computer = Some(rushdino_agent::ClientTask::Capabilities);
    assert_eq!(answer_from_chat(&computer, "ok"), None);
}

#[tokio::test]
async fn the_oldest_question_in_the_chat_takes_the_message() {
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_secs(2));
    let asking = gate.clone();
    let waiter = tokio::spawn(async move {
        asking
            .request_input_as(
                "req-chat".into(),
                "session-1",
                "desktop",
                Some("run-1"),
                InputRequestPayload {
                    spec: spec(field(
                        InputFieldType::Select,
                        &[("Web", "web"), ("Mobile", "mobile")],
                    )),
                },
            )
            .await
    });
    for _ in 0..2000 {
        if gate.has_pending("req-chat") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    assert!(try_answer_question(&gate, "elsewhere", "web")
        .unwrap()
        .is_none());
    let answered = try_answer_question(&gate, "desktop", "Both, web first")
        .unwrap()
        .expect("the question takes the message");
    assert_eq!(answered.request_id, "req-chat");

    let result = waiter.await.unwrap().unwrap();
    assert_eq!(result.status, InputRequestStatus::Submitted);
    assert_eq!(result.values, Some(json!({"answer": "Both, web first"})));
}
