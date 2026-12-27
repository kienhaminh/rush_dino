//! Model-facing tool declarations compiled from `crates/catalog/tools/` by `build.rs`.
use std::sync::LazyLock;

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: LazyLock<serde_json::Value>,
}

pub struct Discovery {
    pub summary: &'static str,
    pub aliases: &'static [&'static str],
    pub keywords: &'static str,
    pub examples: &'static [&'static str],
}

include!(concat!(env!("OUT_DIR"), "/tool_catalog.rs"));

#[test]
fn manage_bots_variants_share_the_bundled_skill_and_profile_fields() {
    assert!(crate::skills::is_bundled("manage-bots"));
    for tool in [&MANAGE_BOTS, &MANAGE_BOTS_PEER] {
        assert!(tool.description.contains("manage-bots"));
    }

    // Main describes each action separately. Peers receive the same actions as a flat enum.
    let mut main = MANAGE_BOTS.parameters.clone();
    let mut peer = MANAGE_BOTS_PEER.parameters.clone();
    let main_action = main["properties"]["action"].take();
    let peer_action = peer["properties"]["action"].take();
    let actions: Vec<_> = main_action["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|action| &action["const"])
        .collect();
    assert_eq!(serde_json::json!(actions), peer_action["enum"]);
    assert_eq!(main, peer);
    let fields = &main["properties"];
    assert!(fields.get("rules").is_none());
    for field in ["display_name", "team_role"] {
        assert_eq!(fields[field]["maxLength"], 40);
        assert!(fields[field]["pattern"].is_string());
    }
    assert_eq!(fields["display_name"]["minLength"], 1);
    assert!(fields["team_role"].get("minLength").is_none());
    for field in ["expected_revision", "system_prompt"] {
        assert!(fields[field].is_object());
        assert!(MANAGE_BOTS_ROSTER.parameters["properties"]
            .get(field)
            .is_none());
    }
}
