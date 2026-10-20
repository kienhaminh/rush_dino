use std::collections::HashSet;

use rushdino_common::AppError;
use serde_json::json;

use super::select_workflow_session_tool_names;

#[test]
fn workflow_session_tool_policy_preserves_frozen_authority() {
    let available = HashSet::from([
        "read".to_owned(),
        "write".to_owned(),
        "bash".to_owned(),
        "workflow".to_owned(),
        "task".to_owned(),
        "agent_inbox".to_owned(),
        "request_user_input".to_owned(),
        "coding_agent".to_owned(),
    ]);
    let cases = [
        (
            "new live tools do not expand a frozen allowlist",
            vec!["read"],
            vec!["read"],
        ),
        ("an empty frozen allowlist stays empty", vec![], vec![]),
        (
            "frozen management and foreground tools remain blocked",
            vec![
                "read",
                "workflow",
                "task",
                "agent_inbox",
                "request_user_input",
                "coding_agent",
            ],
            vec!["read"],
        ),
        (
            "tools disabled in this runtime are dropped, not fatal",
            vec!["read", "knowledge_graph"],
            vec!["read"],
        ),
    ];

    for (contract, frozen, expected) in cases {
        let frozen = frozen.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let expected = expected.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            select_workflow_session_tool_names(&frozen, &available).unwrap(),
            expected,
            "{contract}"
        );
    }
}

#[test]
fn a_workflow_agent_can_always_ask_main() {
    let available = HashSet::from(["read".to_owned(), "ask_main".to_owned()]);
    for (contract, frozen) in [
        ("an explicit allowlist", vec!["read".to_owned()]),
        ("an empty allowlist", Vec::new()),
        ("an allowlist naming it", vec!["ask_main".to_owned()]),
    ] {
        assert!(
            select_workflow_session_tool_names(&frozen, &available)
                .unwrap()
                .contains(&"ask_main".to_owned()),
            "{contract}"
        );
    }
}

#[test]
fn legacy_epoch_agent_without_frozen_tools_is_detectable() {
    let agent: crate::epoch::EpochAgent = serde_json::from_value(json!({
        "name": "reviewer",
        "system_prompt": "Review evidence."
    }))
    .unwrap();

    assert_eq!(agent.tools, None);
    let epoch = crate::epoch::Epoch {
        id: "legacy".to_owned(),
        digest: "legacy".to_owned(),
        snapshot: crate::epoch::EpochSnapshot {
            layers: crate::system_prompt::PromptLayers {
                l1_static: String::new(),
                l2_slow: String::new(),
                l3_fast: String::new(),
                project_context: String::new(),
                guidance: String::new(),
                pinned_instructions: String::new(),
            },
            agents: vec![agent],
            tool_digest: "legacy".to_owned(),
        },
    };
    assert!(matches!(
        epoch.require_agent_tools("reviewer"),
        Err(AppError::Validation(message)) if message.contains("agent_tools_not_in_epoch")
    ));
}
