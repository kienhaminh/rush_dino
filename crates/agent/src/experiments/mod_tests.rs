use super::VariantSpec;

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
