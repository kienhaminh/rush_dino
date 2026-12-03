use serde_json::{Map, Value};

/// Codex features a confined app server runs with; every caller turns off the rest.
pub(crate) type Features = [(&'static str, bool)];

/// Confined feature matrix shared by Codex dictation and Codex image generation.
pub(crate) const fn codex_features(
    realtime_conversation: bool,
    image_generation: bool,
) -> [(&'static str, bool); 14] {
    [
        ("realtime_conversation", realtime_conversation),
        ("image_generation", image_generation),
        ("shell_tool", false),
        ("unified_exec", false),
        ("apps", false),
        ("plugins", false),
        ("multi_agent", false),
        ("view_image", false),
        ("in_app_browser", false),
        ("browser_use", false),
        ("browser_use_full_cdp_access", false),
        ("browser_use_external", false),
        ("computer_use", false),
        ("web_search_request", false),
    ]
}

pub(crate) fn features_json(features: &Features) -> Value {
    Value::Object(
        features
            .iter()
            .map(|(name, enabled)| ((*name).to_owned(), Value::Bool(*enabled)))
            .collect::<Map<_, _>>(),
    )
}

/// `config.toml` for an isolated `CODEX_HOME`: no web search, ephemeral credentials and
/// `features` in order.
pub(crate) fn isolated_config(features: &Features) -> String {
    let mut config = String::from(
        "web_search = \"disabled\"\ncli_auth_credentials_store = \"ephemeral\"\n[features]\n",
    );
    for (name, enabled) in features {
        config.push_str(&format!("{name} = {enabled}\n"));
    }
    config
}
