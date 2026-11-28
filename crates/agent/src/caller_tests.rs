use super::*;

#[tokio::test]
async fn a_caller_round_trips_from_the_turn_to_a_tool_context() {
    let context = ToolExecutionContext {
        actor_id: "bronto".into(),
        session_id: Some("s1".into()),
        conversation_id: Some("inbox-bronto@desktop".into()),
        run_id: Some("r1".into()),
        delegation_depth: 1,
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: Some("root".into()),
        root_chat: Some(RootChat {
            session_id: Some("s0".into()),
            conversation_id: "desktop".into(),
        }),
        parent_context: None,
        turn: Turn::Agent,
        permission_policy: PermissionPolicy::FullAccess,
        permission_task: Some("operator task".into()),
        mission_id: Some("mission-1".into()),
        hop_count: 1,
        permission_verified: true,
        oversight: None,
    };
    let caller =
        crate::runtime_context::with_tool_execution_context(context, async { Caller::current() })
            .await
            .unwrap();
    let back = caller.context();
    assert_eq!(back.permission_policy, PermissionPolicy::FullAccess);
    assert_eq!(back.permission_task.as_deref(), Some("operator task"));
    let serialized = serde_json::to_string(&caller).unwrap();
    let restored: Caller = serde_json::from_str(&serialized).unwrap();
    assert_eq!(restored.permission_policy, PermissionPolicy::FullAccess);
    assert_eq!(restored.permission_task.as_deref(), Some("operator task"));
    let legacy: Caller = serde_json::from_str(r#"{"actor":"bronto"}"#).unwrap();
    assert_eq!(legacy.permission_policy, PermissionPolicy::Standard);
    assert_eq!(legacy.permission_task, None);
    assert!(serde_json::from_str::<Caller>(
        r#"{"actor":"bronto","permissionPolicy":"unknown"}"#
    )
    .is_err());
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

/// Actor `main` in a turn of `turn`.
fn main_as(turn: Turn, depth: u8, conversation: &str) -> Caller {
    Caller {
        actor: MAIN.into(),
        depth,
        conversation: Some(conversation.into()),
        turn,
        ..Default::default()
    }
}

fn main(depth: u8, conversation: &str) -> Caller {
    main_as(Turn::Main, depth, conversation)
}

/// Actor `main` at depth 0 in every turn that is not Main's in an operator chat.
fn main_but_not_main() -> [(&'static str, Caller); 3] {
    [
        ("delegate of Main", main(1, "desktop")),
        (
            "Main inbox turn",
            main_as(Turn::Agent, 0, "inbox-main@desktop"),
        ),
        ("background session", main_as(Turn::Background, 0, "bg")),
    ]
}

#[test]
fn only_main_s_own_turn_in_an_operator_chat_is_main() {
    assert!(!agent(0).is_main(), "a teammate");
    for (who, caller) in main_but_not_main() {
        assert!(!caller.is_main(), "{who}");
    }
    let mut forged = agent(0);
    forged.turn = Turn::Main;
    assert!(!forged.is_main(), "a teammate marked Main");
    assert!(!Caller::default().is_main());
    assert!(main(0, "desktop").is_main());
    assert!(main_as(Turn::Background, 0, "bg").reads_only());
    assert!(!main(0, "desktop").reads_only());
    assert!(!agent(0).reads_only());
}

#[test]
fn a_role_survives_the_trip_through_a_tool_context() {
    for turn in [Turn::Agent, Turn::Main, Turn::Background] {
        let caller = main_as(turn, 0, "c");
        assert_eq!(caller.context().turn, turn);
    }
    let json = serde_json::to_value(main_as(Turn::Agent, 0, "c")).unwrap();
    assert!(
        json.get("turn").is_none(),
        "the default turn is not written"
    );
    let json = serde_json::to_value(main_as(Turn::Background, 0, "c")).unwrap();
    assert_eq!(json["turn"], "background");
}

#[test]
fn only_the_operator_and_main_read_sessions() {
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
    assert!(sees_session(Some(&main(0, "desktop"))));
    assert!(sees_session(None), "the operator");
}

#[test]
fn only_main_starts_turns() {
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
    assert!(may_start_turn(Some(&main(0, "desktop"))).is_ok());
    assert!(may_start_turn(None).is_ok(), "the operator");
}

#[test]
fn an_agent_started_turn_is_marked_as_the_agent_s_and_the_operator_s_is_not() {
    let main = Caller {
        actor: MAIN.into(),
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
