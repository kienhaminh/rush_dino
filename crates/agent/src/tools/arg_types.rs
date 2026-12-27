//! Argument types several tools share, so a closed set reads as an enum in every schema.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};

/// Reasoning effort.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EffortArg {
    /// No effort of the bot's own: the model's default applies.
    #[serde(alias = "")]
    Default,
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Adaptive,
}

impl EffortArg {
    /// The stored spelling; `Default` is the empty string that clears the setting.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Adaptive => "adaptive",
        }
    }
}

/// Model capability tier.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModelTierArg {
    /// Simple, high-volume work: the cheapest capable model.
    Fast,
    /// Ordinary work.
    Balanced,
    /// Deep reasoning or complex coding: the most capable model.
    Deep,
}

impl ModelTierArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Deep => "deep",
        }
    }
}

/// Deserializes a list of names given as an array or, as older calls did, as one comma-separated
/// string. The schema shows the array.
pub(crate) fn deserialize_names<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<Vec<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Names {
        List(Vec<String>),
        Text(String),
    }
    let names = Option::<Names>::deserialize(deserializer)?;
    if let Some(Names::List(list)) = &names {
        if list
            .iter()
            .any(|name| name.trim().is_empty() || name.contains(','))
        {
            return Err(serde::de::Error::custom(
                "use one non-empty skill name per entry",
            ));
        }
    }
    Ok(names.map(|names| match names {
        Names::List(list) => list
            .into_iter()
            .map(|name| name.trim().to_owned())
            .collect(),
        Names::Text(text) => text
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect(),
    }))
}

#[cfg(test)]
#[path = "arg_types_tests.rs"]
mod tests;
