use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, Provider, ProviderProfile},
    AppConfig,
};

use super::{
    promotion::{apply_to_config, Change},
    VariantModel, VariantSpec,
};

#[test]
fn persisted_variant_subsets_rename_only_legacy_workflow_names() {
    let spec: VariantSpec = serde_json::from_str(
        r#"{
            "model":{"profileId":"profile","model":"model"},
            "prompt":{},
            "skills":["plan-orchestration","planning-notes"],
            "tools":["plan","planning","shell"],
            "agents":[],
            "compaction":{"maxContextTokens":1000,"threshold":0.75,"keepRecent":0.4}
        }"#,
    )
    .expect("decode persisted Variant spec");

    assert_eq!(spec.tools, ["workflow", "planning", "shell"]);
    assert_eq!(spec.skills, ["workflow-orchestration", "planning-notes"]);
}

#[test]
fn promoting_a_model_points_main_chat_at_it() {
    let mut config = AppConfig {
        profiles: vec![ProviderProfile {
            id: "profile".to_owned(),
            name: "Profile".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            base_url: None,
        }],
        ..AppConfig::default()
    };
    let to = |profile_id: &str| Change::Model {
        from: None,
        to: VariantModel {
            profile_id: profile_id.to_owned(),
            model: "promoted".to_owned(),
        },
    };

    apply_to_config(&[to("profile")], &mut config).expect("promote the model");
    assert_eq!(
        config.chat_model_choice,
        Some(ChatModelChoice {
            profile_id: "profile".to_owned(),
            model: "promoted".to_owned(),
        })
    );

    assert!(apply_to_config(&[to("missing")], &mut config).is_err());
    assert_eq!(config.chat_model_for("profile"), Some("promoted"));
}
