mod paths;
mod resources;
mod workspace;

use std::collections::HashSet;

use crate::config::ProviderProfile;

use super::types::{OrchestrationConfig, PilotConfig, PilotSetupError, PilotSetupErrorCode};

const CURRENT_PILOT_VERSION: u32 = 1;

impl OrchestrationConfig {
    pub fn validate(&self, provider_profiles: &[ProviderProfile]) -> Vec<PilotSetupError> {
        self.pilot
            .as_ref()
            .map(|pilot| pilot.validate(provider_profiles))
            .unwrap_or_default()
    }
}

impl PilotConfig {
    /// Validate setup data without exposing config values in returned errors.
    /// Activation and dispatch remain server-owned decisions after validation.
    pub fn validate(&self, provider_profiles: &[ProviderProfile]) -> Vec<PilotSetupError> {
        let mut errors = Vec::new();
        if self.version != CURRENT_PILOT_VERSION {
            errors.push(error(
                PilotSetupErrorCode::UnsupportedVersion,
                "version",
                "The orchestration pilot configuration version is unsupported.",
            ));
        }
        if self.enabled != self.exclusive {
            errors.push(error(
                PilotSetupErrorCode::ExecutionUnsupported,
                "enabled",
                "Pilot activation requires enabled and exclusive together.",
            ));
        }

        if self.test_barrier_dir.is_some() && !self.test_mode {
            errors.push(error(
                PilotSetupErrorCode::TestBarrierRequiresTestMode,
                "test_barrier_dir",
                "Test barriers require test mode.",
            ));
        }

        require_items(&self.workspaces, "workspaces", &mut errors);
        require_items(&self.scopes, "scopes", &mut errors);
        require_items(&self.budgets, "budgets", &mut errors);
        require_items(
            &self.connection_profiles,
            "connection_profiles",
            &mut errors,
        );

        let scope_ids = unique_ids(
            self.scopes.iter().map(|item| item.id.as_str()),
            "scopes",
            &mut errors,
        );
        let budget_ids = unique_ids(
            self.budgets.iter().map(|item| item.id.as_str()),
            "budgets",
            &mut errors,
        );
        unique_ids(
            self.workspaces.iter().map(|item| item.id.as_str()),
            "workspaces",
            &mut errors,
        );
        let connection_ids = unique_ids(
            self.connection_profiles.iter().map(|item| item.id()),
            "connection_profiles",
            &mut errors,
        );

        for workspace in &self.workspaces {
            workspace::validate_workspace(
                workspace,
                &scope_ids,
                &budget_ids,
                &connection_ids,
                &mut errors,
            );
        }
        resources::validate_resources(self, provider_profiles, &mut errors);
        errors
    }
}

pub(super) fn error(
    code: PilotSetupErrorCode,
    field: &'static str,
    message: &'static str,
) -> PilotSetupError {
    PilotSetupError {
        code,
        field,
        message,
    }
}

fn require_items<T>(items: &[T], field: &'static str, errors: &mut Vec<PilotSetupError>) {
    if items.is_empty() {
        errors.push(error(
            PilotSetupErrorCode::MissingRequiredList,
            field,
            "At least one item is required.",
        ));
    }
}

fn unique_ids<'a>(
    ids: impl Iterator<Item = &'a str>,
    field: &'static str,
    errors: &mut Vec<PilotSetupError>,
) -> HashSet<String> {
    let mut seen = HashSet::new();
    for id in ids {
        if !is_valid_id(id) {
            errors.push(error(
                PilotSetupErrorCode::InvalidId,
                field,
                "An identifier is invalid.",
            ));
        }
        if !seen.insert(id.to_owned()) {
            errors.push(error(
                PilotSetupErrorCode::DuplicateId,
                field,
                "Identifiers must be unique.",
            ));
        }
    }
    seen
}

pub(super) fn is_valid_id(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'))
        && value.len() <= 64
}

pub(super) fn is_valid_env_name(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn validate_named_items(
    items: &[String],
    field: &'static str,
    errors: &mut Vec<PilotSetupError>,
) {
    let mut seen = HashSet::new();
    if items
        .iter()
        .any(|item| !is_valid_id(item) || !seen.insert(item.as_str()))
    {
        errors.push(error(
            PilotSetupErrorCode::InvalidId,
            field,
            "An identifier is invalid or duplicated.",
        ));
    }
}
