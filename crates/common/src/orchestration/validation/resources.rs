use std::collections::HashSet;

use semver::Version;

use crate::{
    config::ProviderProfile,
    orchestration::{
        FakeProbeConfig, PilotBudget, PilotCliAuthMode, PilotCliVersionPolicy, PilotConfig,
        PilotConnectionProfile, PilotNetworkPolicy, PilotScope, PilotSetupError,
        PilotSetupErrorCode,
    },
};

use super::{error, is_valid_id, paths::validate_absolute_existing_path, validate_named_items};

pub(super) fn validate_resources(
    pilot: &PilotConfig,
    provider_profiles: &[ProviderProfile],
    errors: &mut Vec<PilotSetupError>,
) {
    for scope in &pilot.scopes {
        validate_scope(scope, errors);
    }
    for budget in &pilot.budgets {
        validate_budget(budget, errors);
    }
    for connection in &pilot.connection_profiles {
        validate_connection(
            connection,
            pilot.test_mode,
            provider_profiles,
            &pilot.budgets,
            errors,
        );
    }
}

fn validate_scope(scope: &PilotScope, errors: &mut Vec<PilotSetupError>) {
    validate_named_items(
        &scope.allowed_operations,
        "scopes.allowed_operations",
        errors,
    );
    validate_named_items(&scope.allowed_tools, "scopes.allowed_tools", errors);
    if let PilotNetworkPolicy::Allowlist { hosts } = &scope.network_policy {
        let mut seen_hosts = HashSet::new();
        if hosts.is_empty()
            || hosts
                .iter()
                .any(|host| !is_network_host(host) || !seen_hosts.insert(host.as_str()))
        {
            errors.push(error(
                PilotSetupErrorCode::InvalidNetworkPolicy,
                "scopes.network_policy",
                "The network allowlist is empty or invalid.",
            ));
        }
    }
}

// Hostnames/IPs only: URLs can carry userinfo credentials and must not reach metadata.
fn is_network_host(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
        || (host.len() <= 253
            && host
                .strip_suffix('.')
                .unwrap_or(host)
                .split('.')
                .all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
}

fn validate_budget(budget: &PilotBudget, errors: &mut Vec<PilotSetupError>) {
    if budget.max_attempts == 0
        || budget.max_tokens == 0
        || budget.max_wall_time_seconds == 0
        || budget.max_wall_time_seconds > 31_536_000
        || budget.max_tokens > i64::MAX as u64
        || budget.max_planning_attempts == 0
        || budget.max_planning_attempts > budget.max_attempts
        || budget.max_active_processes == 0
        || budget.max_plan_nodes == 0
        || budget.max_output_bytes == 0
        || budget.max_output_bytes > i64::MAX as u64
        || budget.max_artifact_bytes == 0
        || budget.max_artifact_bytes > i64::MAX as u64
        || budget
            .max_cost_usd
            .is_some_and(|cost| !cost.is_finite() || cost <= 0.0 || cost > 1_000_000_000.0)
    {
        errors.push(error(
            PilotSetupErrorCode::InvalidBudget,
            "budgets",
            "Budget limits must be finite and greater than zero.",
        ));
    }
}

fn validate_connection(
    connection: &PilotConnectionProfile,
    test_mode: bool,
    provider_profiles: &[ProviderProfile],
    budgets: &[PilotBudget],
    errors: &mut Vec<PilotSetupError>,
) {
    match connection {
        PilotConnectionProfile::NativeCli {
            installation_id,
            executable,
            version_policy,
            auth_mode,
            home,
            config_dir,
            ..
        } => validate_native_cli(
            installation_id,
            executable,
            version_policy,
            auth_mode,
            home,
            config_dir.as_deref(),
            errors,
        ),
        PilotConnectionProfile::Api {
            provider_profile_id,
            ..
        } => {
            if !provider_profiles
                .iter()
                .any(|profile| profile.id == *provider_profile_id)
            {
                errors.push(error(
                    PilotSetupErrorCode::UnknownProviderProfile,
                    "connection_profiles.provider_profile_id",
                    "An API connection refers to an unknown provider profile.",
                ));
            }
        }
        PilotConnectionProfile::Fake { probe, .. } => {
            if !test_mode {
                errors.push(error(
                    PilotSetupErrorCode::FakeRequiresTestMode,
                    "connection_profiles",
                    "Fake connections require test mode.",
                ));
            }
            if let Some(probe) = probe {
                validate_fake_probe(probe, budgets, errors);
            }
        }
    }
}

fn validate_fake_probe(
    probe: &FakeProbeConfig,
    budgets: &[PilotBudget],
    errors: &mut Vec<PilotSetupError>,
) {
    validate_absolute_existing_path(
        &probe.executable,
        false,
        "connection_profiles.probe.executable",
        errors,
    );
    validate_absolute_existing_path(&probe.home, true, "connection_profiles.probe.home", errors);
    validate_absolute_existing_path(
        &probe.config_dir,
        true,
        "connection_profiles.probe.config_dir",
        errors,
    );
    for path in &probe.path {
        validate_absolute_existing_path(path, true, "connection_profiles.probe.path", errors);
    }

    if !is_valid_id(&probe.account_id) || !is_valid_id(&probe.keychain_scope) {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.probe",
            "The fake probe identifiers are invalid.",
        ));
    }
    if probe.version != "1" {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.probe.version",
            "The fake probe protocol version is unsupported.",
        ));
    }
    let mut classes = HashSet::new();
    if probe.allowed_classes.is_empty()
        || probe
            .allowed_classes
            .iter()
            .any(|class| !classes.insert(*class))
    {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.probe.allowed_classes",
            "The fake probe class allowlist is empty or duplicated.",
        ));
    }
    if !(1..=30_000).contains(&probe.timeout_ms)
        || !(1..=65_536).contains(&probe.max_output_bytes)
        || !(1..=3_600).contains(&probe.freshness_seconds)
    {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.probe",
            "Fake probe resource limits are outside the supported bounds.",
        ));
    }
    if !is_valid_id(&probe.setup_budget_id) {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.probe.setup_budget_id",
            "The fake probe setup budget identifier is invalid.",
        ));
    } else if !budgets
        .iter()
        .any(|budget| budget.id == probe.setup_budget_id)
    {
        errors.push(error(
            PilotSetupErrorCode::MissingReference,
            "connection_profiles.probe.setup_budget_id",
            "The fake probe setup budget does not exist.",
        ));
    }
}

fn validate_native_cli(
    installation_id: &str,
    executable: &std::path::Path,
    version_policy: &PilotCliVersionPolicy,
    auth_mode: &PilotCliAuthMode,
    home: &std::path::Path,
    config_dir: Option<&std::path::Path>,
    errors: &mut Vec<PilotSetupError>,
) {
    if !is_valid_id(installation_id) {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.installation_id",
            "A CLI installation identifier is invalid.",
        ));
    }
    validate_absolute_existing_path(executable, false, "connection_profiles.executable", errors);
    if let PilotCliVersionPolicy::Exact { version } | PilotCliVersionPolicy::Minimum { version } =
        version_policy
    {
        if Version::parse(version).is_err() {
            errors.push(error(
                PilotSetupErrorCode::InvalidConnectionProfile,
                "connection_profiles.version_policy",
                "The CLI version policy is invalid.",
            ));
        }
    }
    validate_absolute_existing_path(home, true, "connection_profiles.home", errors);
    if let Some(config_dir) = config_dir {
        validate_absolute_existing_path(config_dir, true, "connection_profiles.config_dir", errors);
    }
    if matches!(auth_mode, PilotCliAuthMode::Isolated) && config_dir.is_none() {
        errors.push(error(
            PilotSetupErrorCode::InvalidConnectionProfile,
            "connection_profiles.config_dir",
            "Isolated CLI authentication requires an explicit config directory.",
        ));
    }
}
