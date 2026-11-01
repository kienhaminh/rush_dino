use std::path::PathBuf;

use rushdino_common::init;
use serde_json::{Map, Value};

/// Codex features a confined app server runs with; every caller turns off the rest.
pub(crate) type Features = [(&'static str, bool)];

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

/// The canonical RushDino homes a confined worker must never reach.
pub(crate) fn protected_homes() -> Vec<PathBuf> {
    let mut protected = Vec::new();
    for candidate in [
        init::canonical_home_dir(),
        std::env::var_os("RUSHDINO_HOME")
            .map(PathBuf::from)
            .unwrap_or_default(),
    ] {
        if candidate.as_os_str().is_empty() {
            continue;
        }
        if let Ok(path) = candidate.canonicalize() {
            if !protected.contains(&path) {
                protected.push(path);
            }
        }
    }
    protected
}
