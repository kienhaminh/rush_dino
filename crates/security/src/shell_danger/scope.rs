/// Workspace bounds for deciding whether a shell cleanup/git command stays within the agent's workspace.
#[derive(Debug, Clone, Copy)]
pub struct WorkspaceScope<'a> {
    pub workspace: &'a std::path::Path,
    pub cwd: &'a std::path::Path,
    pub worktree_fenced: bool,
}

pub(super) fn rm_targets_inside_workspace(
    args: &[String],
    scope: Option<WorkspaceScope<'_>>,
) -> bool {
    let Some(scope) = scope else {
        return false;
    };
    let mut targets = Vec::new();
    let mut after_double_dash = false;
    for arg in args {
        if !after_double_dash && arg == "--" {
            after_double_dash = true;
            continue;
        }
        if !after_double_dash && arg.starts_with('-') {
            continue;
        }
        targets.push(arg.as_str());
    }
    !targets.is_empty()
        && targets
            .into_iter()
            .all(|target| is_safe_workspace_target(target, scope.workspace, scope.cwd, false))
}

pub(super) fn find_targets_inside_workspace(
    args: &[String],
    scope: Option<WorkspaceScope<'_>>,
) -> bool {
    let Some(scope) = scope else {
        return false;
    };
    let roots: Vec<&str> = args
        .iter()
        .take_while(|arg| !arg.starts_with('-') && *arg != "!" && *arg != "(")
        .map(String::as_str)
        .collect();
    if roots.is_empty() {
        return is_safe_workspace_target(".", scope.workspace, scope.cwd, true);
    }
    roots
        .into_iter()
        .all(|root| is_safe_workspace_target(root, scope.workspace, scope.cwd, true))
}

fn lexical_normalize(path: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    Some(out)
}

pub(super) fn is_safe_workspace_target(
    target: &str,
    workspace: &std::path::Path,
    cwd: &std::path::Path,
    allow_workspace_root_for_find: bool,
) -> bool {
    if target.is_empty()
        || target.starts_with('~')
        || target.contains('$')
        || target.contains('`')
    {
        return false;
    }
    let Some(norm_workspace) = workspace
        .canonicalize()
        .ok()
        .or_else(|| lexical_normalize(workspace))
    else {
        return false;
    };
    let Some(norm_cwd) = cwd.canonicalize().ok().or_else(|| lexical_normalize(cwd)) else {
        return false;
    };
    if !norm_workspace.is_absolute() || norm_workspace == std::path::Path::new("/") {
        return false;
    }
    if !norm_cwd.starts_with(&norm_workspace) {
        return false;
    }
    let candidate = if std::path::Path::new(target).is_absolute() {
        std::path::PathBuf::from(target)
    } else {
        norm_cwd.join(target)
    };
    let Some(resolved) = lexical_normalize(&candidate) else {
        return false;
    };
    if !resolved.starts_with(&norm_workspace) {
        return false;
    }
    if resolved == norm_workspace {
        return allow_workspace_root_for_find;
    }
    // Reject globbing a direct wildcard like `*` inside the workspace root only if it's `*`,
    // whereas `dist/*` or `target/*.tmp` lives under a subdirectory; keep simple check for subpaths.
    !target.trim().eq("*")
}
