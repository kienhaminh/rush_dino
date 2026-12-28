use super::*;

const MAIN: &str = "9cb11a04-b70b-4738-b06e-81e6ed6a4c1f";

#[tokio::test]
async fn a_caller_round_trips_from_the_turn_to_a_tool_context() {
    let context = ToolExecutionContext {
        actor_id: "bronto".into(),
        session_id: Some("s1".into()),
        conversation_id: Some("inbox-bronto@desktop".into()),
        run_id: Some("r1".into()),
        delegation_depth: 1,
        workspace_override: None,
        space_binding: crate::space_binding::SpaceBinding::None,
        root_run_id: Some("root".into()),
        root_chat: Some(RootChat {
            session_id: Some("s0".into()),
            conversation_id: "desktop".into(),
        }),
        trigger: Default::default(),
        turn: TurnAuthority::Agent,
        mission_id: Some("mission-1".into()),
        hop_count: 1,
        ..Default::default()
    };
    let caller = Caller::from_context(&context).unwrap();
    let back = caller.context();
    assert_eq!(back.mission_id.as_deref(), Some("mission-1"));
    let serialized = serde_json::to_string(&caller).unwrap();
    let restored: Caller = serde_json::from_str(&serialized).unwrap();
    assert_eq!(restored.mission_id.as_deref(), Some("mission-1"));
    let legacy: Caller = serde_json::from_str(r#"{"actor":"bronto"}"#).unwrap();
    assert_eq!(legacy.actor, "bronto");
    assert_eq!(back.actor_id, "bronto");
    assert_eq!(back.root_chat.unwrap().conversation_id, "desktop");
}

fn agent(depth: u8) -> Caller {
    Caller {
        actor: "bronto".into(),
        depth,
        ..Default::default()
    }
}

#[test]
fn authors_are_the_operator_or_the_agent() {
    assert_eq!(author(None), OPERATOR);
    assert_eq!(author(Some(&agent(0))), "agent:bronto");
}

/// A primary bot admitted in a turn of `turn`.
fn main_as(turn: TurnAuthority, depth: u8, conversation: &str) -> Caller {
    Caller {
        actor: MAIN.into(),
        actor_is_main: true,
        depth,
        conversation: Some(conversation.into()),
        turn,
        ..Default::default()
    }
}

fn main(depth: u8, conversation: &str) -> Caller {
    main_as(TurnAuthority::Operator, depth, conversation)
}

/// Actor `main` at depth 0 in every turn that is not Main's in an operator chat.
fn main_but_not_main() -> [(&'static str, Caller); 3] {
    [
        ("delegate of Main", main(1, "desktop")),
        (
            "Main inbox turn",
            main_as(TurnAuthority::Agent, 0, "inbox-main@desktop"),
        ),
        (
            "background session",
            main_as(TurnAuthority::Background, 0, "bg"),
        ),
    ]
}

#[test]
fn operator_admission_is_independent_of_default_bot() {
    assert!(!agent(0).is_operator_turn(), "a teammate");
    for (who, caller) in main_but_not_main() {
        assert!(!caller.is_operator_turn(), "{who}");
    }
    let mut forged = agent(0);
    forged.turn = TurnAuthority::Operator;
    assert!(forged.is_operator_turn(), "a directly addressed teammate");
    assert!(!Caller::default().is_operator_turn());
    assert!(main(0, "desktop").is_operator_turn());
    assert!(main_as(TurnAuthority::Background, 0, "bg").reads_only());
    assert!(!main(0, "desktop").reads_only());
    assert!(!agent(0).reads_only());
}

#[test]
fn a_role_survives_the_trip_through_a_tool_context() {
    for turn in [
        TurnAuthority::Agent,
        TurnAuthority::Operator,
        TurnAuthority::Background,
    ] {
        let caller = main_as(turn, 0, "c");
        assert_eq!(caller.context().turn, turn);
    }
    let json = serde_json::to_value(main_as(TurnAuthority::Agent, 0, "c")).unwrap();
    assert!(
        json.get("turn").is_none(),
        "the default turn is not written"
    );
    let json = serde_json::to_value(main_as(TurnAuthority::Background, 0, "c")).unwrap();
    assert_eq!(json["turn"], "background");
}

#[test]
fn only_the_operator_reads_all_sessions() {
    let mut not_main: Vec<(&str, Caller)> = main_but_not_main().into();
    not_main.push(("teammate", agent(0)));
    not_main.push(("nested teammate", agent(1)));
    for (who, caller) in &not_main {
        assert!(!sees_session(Some(caller)), "{who}");
        assert!(matches!(
            ensure_sees_session(Some(caller), "session"),
            Err(AppError::NotFound(_))
        ));
    }
    assert!(!sees_session(Some(&main(0, "desktop"))));
    assert!(sees_session(None), "the operator");
}

#[test]
fn only_operator_starts_turns() {
    let refused = |caller: &Caller| {
        matches!(
            may_start_turn(Some(caller)),
            Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: TURN_FORBIDDEN,
                ..
            })
        )
    };
    let mut not_main: Vec<(&str, Caller)> = main_but_not_main().into();
    not_main.push(("teammate", agent(0)));
    for (who, caller) in not_main {
        assert!(refused(&caller), "{who}");
    }
    assert!(may_start_turn(Some(&main(0, "desktop"))).is_err());
    assert!(may_start_turn(None).is_ok(), "the operator");
}

#[test]
fn an_agent_started_turn_is_marked_as_the_agent_s_and_the_operator_s_is_not() {
    let main = Caller {
        actor: MAIN.into(),
        actor_is_main: true,
        ..Default::default()
    };
    let input = turn_input(Some(&main), "Summarize the notes");
    assert_ne!(input, "Summarize the notes");
    assert_eq!(agent_turn(&input), Some((MAIN, "Summarize the notes")));
    assert_eq!(
        turn_input(None, "Summarize the notes"),
        "Summarize the notes"
    );
    assert_eq!(agent_turn("Summarize the notes"), None);
    assert_eq!(agent_turn("[Started by agent main"), None);
}
