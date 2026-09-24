use std::collections::HashSet;

use crate::orchestration::{PilotSetupError, PilotSetupErrorCode, PilotWorkspace};

use super::{
    error, is_valid_env_name,
    paths::{validate_relative_path, validate_workspace_root},
    validate_named_items,
};

pub(super) fn validate_workspace(
    workspace: &PilotWorkspace,
    scope_ids: &HashSet<String>,
    budget_ids: &HashSet<String>,
    connection_ids: &HashSet<String>,
    errors: &mut Vec<PilotSetupError>,
) {
    validate_workspace_root(&workspace.root, "workspaces.root", errors);

    if workspace.allowed_base_refs.is_empty() {
        errors.push(error(
            PilotSetupErrorCode::MissingRequiredList,
            "workspaces.allowed_base_refs",
            "At least one base reference is required.",
        ));
    }
    let mut refs = HashSet::new();
    if workspace
        .allowed_base_refs
        .iter()
        .any(|item| !is_valid_git_ref(item) || !refs.insert(item.as_str()))
    {
        errors.push(error(
            PilotSetupErrorCode::InvalidReference,
            "workspaces.allowed_base_refs",
            "A base reference is invalid or duplicated.",
        ));
    }

    for path in &workspace.editable_paths {
        validate_relative_path(
            &workspace.root,
            path,
            false,
            false,
            "workspaces.editable_paths",
            errors,
        );
    }
    let mut test_ids = HashSet::new();
    for test in &workspace.tests {
        if !super::is_valid_id(&test.id) {
            errors.push(error(
                PilotSetupErrorCode::InvalidId,
                "workspaces.tests.id",
                "An approved test identifier is invalid.",
            ));
        }
        if !test_ids.insert(test.id.as_str()) {
            errors.push(error(
                PilotSetupErrorCode::DuplicateId,
                "workspaces.tests.id",
                "Approved test identifiers must be unique within a workspace.",
            ));
        }
        if test.argv.is_empty()
            || test
                .argv
                .iter()
                .any(|arg| arg.trim().is_empty() || arg.contains('\0'))
        {
            errors.push(error(
                PilotSetupErrorCode::InvalidArgumentVector,
                "workspaces.tests.argv",
                "An approved test must have a non-empty argument vector without NUL bytes.",
            ));
        }
        validate_relative_path(
            &workspace.root,
            &test.cwd,
            true,
            true,
            "workspaces.tests.cwd",
            errors,
        );
        let mut env_names = HashSet::new();
        if test
            .allowed_env_names
            .iter()
            .any(|name| !is_valid_env_name(name) || !env_names.insert(name.as_str()))
        {
            errors.push(error(
                PilotSetupErrorCode::InvalidEnvironmentName,
                "workspaces.tests.allowed_env_names",
                "An environment name is invalid or duplicated.",
            ));
        }
    }

    validate_named_items(
        &workspace.required_toolchains,
        "workspaces.required_toolchains",
        errors,
    );
    for input in &workspace.required_inputs {
        validate_relative_path(
            &workspace.root,
            input,
            true,
            false,
            "workspaces.required_inputs",
            errors,
        );
    }

    if !scope_ids.contains(&workspace.scope_id) {
        errors.push(error(
            PilotSetupErrorCode::MissingReference,
            "workspaces.scope_id",
            "A workspace refers to an unknown scope.",
        ));
    }
    if !budget_ids.contains(&workspace.budget_id) {
        errors.push(error(
            PilotSetupErrorCode::MissingReference,
            "workspaces.budget_id",
            "A workspace refers to an unknown budget.",
        ));
    }
    if workspace.connection_profile_ids.is_empty() {
        errors.push(error(
            PilotSetupErrorCode::MissingRequiredList,
            "workspaces.connection_profile_ids",
            "At least one connection profile is required.",
        ));
    }
    let mut seen_connections = HashSet::new();
    for id in &workspace.connection_profile_ids {
        if !seen_connections.insert(id.as_str()) {
            errors.push(error(
                PilotSetupErrorCode::DuplicateId,
                "workspaces.connection_profile_ids",
                "Connection profile identifiers must be unique within a workspace.",
            ));
            break;
        }
        if !connection_ids.contains(id) {
            errors.push(error(
                PilotSetupErrorCode::MissingReference,
                "workspaces.connection_profile_ids",
                "A workspace refers to an unknown connection profile.",
            ));
        }
    }
}

fn is_valid_git_ref(value: &str) -> bool {
    if value.is_empty()
        || value.starts_with('/')
        || value.ends_with('/')
        || value.ends_with('.')
        || value.ends_with(".lock")
        || value.contains("//")
        || value.contains("..")
        || value.contains("@{")
    {
        return false;
    }
    value.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with(".lock")
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/'))
    })
}
