use super::AgentListItem;
use rushdino_security::policy::types::{
    AccessMode, BlockBehavior, CredentialProvider, DefaultAction, FilesystemPolicy,
    InferencePolicy, NetworkPolicy, PathRule, ProcessPolicy, SandboxConfig, SandboxPolicy,
};

#[test]
fn agent_list_item_serializes_sandbox_policy_when_present() {
    let item = AgentListItem {
        id: "agent-1".to_owned(),
        name: "Agent 1".to_owned(),
        emoji: "🤖".to_owned(),
        workspace: "/tmp/agent-1".to_owned(),
        description: "test".to_owned(),
        tools: None,
        inbox_enabled: true,
        data_capable: false,
        sandbox_policy: Some(SandboxPolicy {
            version: "1".to_owned(),
            sandbox: SandboxConfig {
                filesystem: FilesystemPolicy {
                    default: DefaultAction::Deny,
                    allow: vec![PathRule {
                        path: "/tmp".into(),
                        mode: AccessMode::ReadWrite,
                    }],
                    deny: vec!["/etc".into()],
                },
                process: ProcessPolicy {
                    allow_privileged: false,
                    max_concurrent: 1,
                    deny_commands: vec!["curl".to_owned()],
                },
                network: NetworkPolicy {
                    default: DefaultAction::Deny,
                    on_block: BlockBehavior::Prompt,
                    allow: vec![],
                },
                inference: InferencePolicy::default(),
            },
            providers: vec![CredentialProvider {
                name: "openai".to_owned(),
                inject: Default::default(),
            }],
        }),
        claim_tags: None,
        temperament: None,
        model_tier: None,
        model: None,
        resolved_model: None,
        model_source: None,
        project_id: None,
        project_name: None,
        team_role: None,
        manager_agent_id: None,
        health: Default::default(),
    };

    let value = serde_json::to_value(item).expect("agent list item should serialize");
    assert!(value.get("sandboxPolicy").is_some());
}

#[test]
fn agent_list_item_does_not_serialize_per_agent_model() {
    let item = AgentListItem {
        id: "agent-1".to_owned(),
        name: "Agent 1".to_owned(),
        emoji: "🤖".to_owned(),
        workspace: "/tmp/agent-1".to_owned(),
        description: "test".to_owned(),
        tools: None,
        inbox_enabled: true,
        data_capable: false,
        sandbox_policy: None,
        claim_tags: None,
        temperament: None,
        model_tier: None,
        model: None,
        resolved_model: None,
        model_source: None,
        project_id: None,
        project_name: None,
        team_role: None,
        manager_agent_id: None,
        health: Default::default(),
    };

    let value = serde_json::to_value(item).expect("agent list item should serialize");
    assert!(value.get("model").is_none());
    assert!(value.get("claimTags").is_none());
    assert!(value.get("claimsTasks").is_none());
    assert_eq!(value["dataCapable"], false);
    assert_eq!(value["inboxEnabled"], true);
}
