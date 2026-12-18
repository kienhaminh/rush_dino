use serde_json::json;

use super::*;
use crate::input_validation::validate_input_spec;

fn card(verdict: PausedVerdict) -> RunPausedMetadata {
    RunPausedMetadata {
        bot_name: "Scout".into(),
        routine: Some("Morning digest".into()),
        verdict,
        summary: "Read 40 of 60 threads.".into(),
        found: (verdict == PausedVerdict::Found).then(|| "Three invoices are overdue.".into()),
        repeated: None,
        steps: 100,
        field_name: PAUSE_FIELD.into(),
        keep_going_value: KEEP_GOING.into(),
        stop_value: STOP_HERE.into(),
    }
}

#[test]
fn the_check_is_read_from_the_first_json_object_and_keeps_only_its_verdicts_detail() {
    let check = parse_check(
        "Here is my check:\n```json\n{\"verdict\":\"found\",\"summary\":\" Found the totals. \",\
         \"found\":\"Q3 is 12% up.\",\"repeated\":\"searching\"}\n```",
    )
    .unwrap();
    assert_eq!(check.verdict, PausedVerdict::Found);
    assert_eq!(check.summary, "Found the totals.");
    assert_eq!(check.found.as_deref(), Some("Q3 is 12% up."));
    assert_eq!(check.repeated, None);

    let looping = parse_check(
        r#"{"verdict":"looping","summary":"Stuck.","repeated":"Opening the same page"}"#,
    )
    .unwrap();
    assert_eq!(looping.repeated.as_deref(), Some("Opening the same page"));
    assert_eq!(looping.found, None);
}

#[test]
fn a_check_without_a_known_verdict_or_a_summary_is_no_check() {
    assert_eq!(parse_check("I made good progress."), None);
    assert_eq!(parse_check(r#"{"verdict":"done","summary":"x"}"#), None);
    assert_eq!(
        parse_check(r#"{"verdict":"progressing","summary":"  "}"#),
        None
    );
    let fallback = fallback_check(100);
    assert_eq!(fallback.verdict, PausedVerdict::Progressing);
    assert!(fallback.summary.contains("100 steps"));
}

#[test]
fn a_long_summary_is_clipped_for_the_card() {
    let long = "a".repeat(400);
    let check = parse_check(&format!(
        r#"{{"verdict":"progressing","summary":"{long}"}}"#
    ))
    .unwrap();
    assert_eq!(check.summary.chars().count(), SUMMARY_MAX_CHARS);
    assert!(check.summary.ends_with('…'));
}

#[test]
fn the_question_is_valid_and_picks_the_answer_the_check_points_to() {
    for (verdict, title, picked) in [
        (PausedVerdict::Progressing, "Keep going?", KEEP_GOING),
        (PausedVerdict::Found, "Here's what I found", STOP_HERE),
        (PausedVerdict::Looping, "Something's wrong", STOP_HERE),
    ] {
        let spec = pause_spec(&card(verdict));
        validate_input_spec(&spec).unwrap();
        assert_eq!(spec.title, title);
        assert_eq!(spec.fields[0].default_value, Some(json!(picked)));
        let values: Vec<_> = spec.fields[0]
            .options
            .iter()
            .map(|o| o.value.as_str())
            .collect();
        assert_eq!(values, [KEEP_GOING, STOP_HERE]);
        let description = spec.description.unwrap();
        assert!(description.starts_with("Scout (Morning digest) paused after 100 steps."));
    }
    let found = pause_spec(&card(PausedVerdict::Found));
    assert!(found
        .description
        .unwrap()
        .ends_with("Three invoices are overdue."));
}

#[test]
fn only_keep_going_keeps_the_run_going() {
    assert!(keeps_going(&InputRequestResult::submitted(
        json!({"choice": "keep_going"})
    )));
    assert!(!keeps_going(&InputRequestResult::submitted(
        json!({"choice": "stop"})
    )));
    assert!(!keeps_going(&InputRequestResult::submitted(
        json!({"other": "keep_going"})
    )));
    assert!(!keeps_going(&InputRequestResult::cancelled()));
}

#[test]
fn only_a_routines_own_run_that_can_ask_pauses() {
    struct Nobody;
    #[async_trait::async_trait]
    impl crate::system_broker::UserInputBroker for Nobody {
        async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
            Ok(InputRequestResult::cancelled())
        }
    }
    let routine = ToolExecutionContext {
        pause_operator: Some(std::sync::Arc::new(Nobody)),
        conversation_id: Some("routine:m1".into()),
        session_id: Some("routine:m1".into()),
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: Some("desktop".into()),
            conversation_id: "desktop".into(),
        }),
        ..Default::default()
    };
    assert!(pauses_at_limit(&routine));

    let delegated = ToolExecutionContext {
        delegation_depth: 1,
        ..routine.clone()
    };
    assert!(!pauses_at_limit(&delegated));
    let quiet = ToolExecutionContext {
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: Some("routine:m1".into()),
            conversation_id: "routine:m1".into(),
        }),
        ..routine.clone()
    };
    assert!(!pauses_at_limit(&quiet));
    let to_telegram = ToolExecutionContext {
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: Some("telegram-dm:1".into()),
            conversation_id: "telegram-dm:1".into(),
        }),
        ..routine.clone()
    };
    assert!(!pauses_at_limit(&to_telegram));
    let chat = ToolExecutionContext {
        conversation_id: Some("desktop".into()),
        ..routine.clone()
    };
    assert!(!pauses_at_limit(&chat));
    let no_operator = ToolExecutionContext {
        pause_operator: None,
        ..routine
    };
    assert!(!pauses_at_limit(&no_operator));
}
