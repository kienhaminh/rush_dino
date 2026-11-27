//! Where a Build project comes from: a local folder, or a GitHub repository cloned into one
//! (docs/features/spaces.md, Build Space).

use std::path::{Path, PathBuf};

use rushdino_common::{AppError, Result};

/// A GitHub repository named by an operator: `https://github.com/<owner>/<repo>[.git]` or
/// `git@github.com:<owner>/<repo>[.git]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubRepo {
    pub owner: String,
    pub repo: String,
    /// The URL as given (trimmed), which `git clone` receives and the project records.
    pub url: String,
}

pub fn parse_github_url(raw: &str) -> Result<GithubRepo> {
    let url = raw.trim();
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .ok_or_else(|| {
            AppError::Validation(format!(
                "`{url}` is not a GitHub repository URL (https://github.com/<owner>/<repo> or git@github.com:<owner>/<repo>.git)"
            ))
        })?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = rest.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(AppError::Validation(format!(
            "`{url}` must name one repository: <owner>/<repo>"
        )));
    };
    let valid = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.starts_with('-')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid(owner) || !valid(repo) {
        return Err(AppError::Validation(format!(
            "`{url}` has an invalid owner or repository name"
        )));
    }
    Ok(GithubRepo {
        owner: owner.to_owned(),
        repo: repo.to_owned(),
        url: url.to_owned(),
    })
}

/// A local folder the operator offers as a project: an existing directory, stored canonical, that
/// is neither the runtime home, inside it, one of its parents, nor the user's home itself. Its
/// turns may write there, so this is a grant of write access.
pub fn validate_folder(
    raw_path: &str,
    runtime_home: &Path,
    user_home: Option<&Path>,
) -> Result<PathBuf> {
    if raw_path.is_empty() {
        return Err(AppError::Validation(
            "project folder path is required".into(),
        ));
    }
    let expanded = expand_home(raw_path, user_home);
    if !Path::new(expanded.as_ref()).is_absolute() {
        return Err(AppError::Validation(format!(
            "project path `{raw_path}` must be an absolute path"
        )));
    }
    let canonical = Path::new(expanded.as_ref()).canonicalize().map_err(|err| {
        AppError::Validation(format!("project path `{raw_path}` is invalid: {err}"))
    })?;
    if !canonical.is_dir() {
        return Err(AppError::Validation(format!(
            "project path `{raw_path}` must be an existing directory"
        )));
    }
    refuse_protected(&canonical, raw_path, runtime_home, user_home)?;
    Ok(canonical)
}

fn refuse_protected(
    canonical: &Path,
    raw_path: &str,
    runtime_home: &Path,
    user_home: Option<&Path>,
) -> Result<()> {
    let runtime_home = runtime_home.canonicalize()?;
    let user_home = user_home.and_then(|path| path.canonicalize().ok());
    if canonical.starts_with(&runtime_home)
        || runtime_home.starts_with(canonical)
        || user_home
            .as_deref()
            .is_some_and(|home| home.starts_with(canonical))
    {
        return Err(AppError::Validation(format!(
            "project path `{raw_path}` overlaps the runtime home or is the user's home directory or one of its parents"
        )));
    }
    Ok(())
}

/// `~/…` resolved against `user_home`; any other path unchanged.
fn expand_home<'a>(raw: &'a str, user_home: Option<&Path>) -> std::borrow::Cow<'a, str> {
    match (raw.strip_prefix("~/"), user_home) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned().into(),
        _ => raw.into(),
    }
}

/// Where `repo` is cloned: `clone_into` (`~/…` allowed) or `~/RushDino/<repo>`. Checked against
/// the same protected folders as `validate_folder` before anything is written, through its
/// nearest existing ancestor.
pub fn clone_target(
    repo: &GithubRepo,
    clone_into: Option<&str>,
    runtime_home: &Path,
    user_home: Option<&Path>,
) -> Result<PathBuf> {
    let dest = match clone_into.map(str::trim).filter(|raw| !raw.is_empty()) {
        Some(raw) => PathBuf::from(expand_home(raw, user_home).as_ref()),
        None => default_clone_folder(
            user_home.ok_or_else(|| {
                AppError::Validation("no home folder to clone into; name a folder".into())
            })?,
            repo,
        ),
    };
    if !dest.is_absolute() {
        return Err(AppError::Validation(format!(
            "clone folder `{}` must be an absolute path",
            dest.display()
        )));
    }
    if dest
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(AppError::Validation(format!(
            "clone folder `{}` must not contain `..`",
            dest.display()
        )));
    }
    let mut existing = dest.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            break;
        };
        rest.push(name.to_os_string());
        existing = parent;
    }
    let resolved = rest
        .into_iter()
        .rev()
        .fold(existing.canonicalize()?, |acc, part| acc.join(part));
    refuse_protected(&resolved, &dest.to_string_lossy(), runtime_home, user_home)?;
    Ok(resolved)
}

/// The folder a repository is cloned into when the operator names none: `~/RushDino/<repo>`.
pub fn default_clone_folder(user_home: &Path, repo: &GithubRepo) -> PathBuf {
    user_home.join("RushDino").join(&repo.repo)
}

/// Clones `repo` into `dest` with the operator's own `git` credentials, never prompting. `dest`
/// must not exist yet, or be an empty folder; its parent is created.
/// How long a clone may take before it is stopped.
const CLONE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

pub async fn clone_into(repo: &GithubRepo, dest: &Path) -> Result<()> {
    if dest.exists() {
        let empty = dest.is_dir() && std::fs::read_dir(dest)?.next().is_none();
        if !empty {
            return Err(AppError::Validation(format!(
                "`{}` already exists and is not empty; pick another folder or add it as a local folder",
                dest.display()
            )));
        }
    } else if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let clone = tokio::process::Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
        .args(["-c", "core.hooksPath=/dev/null", "clone", "--", &repo.url])
        .arg(dest)
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(CLONE_TIMEOUT, clone)
        .await
        .map_err(|_| {
            AppError::Validation(format!(
                "git clone of `{}` did not finish within {} minutes",
                repo.url,
                CLONE_TIMEOUT.as_secs() / 60
            ))
        })?
        .map_err(AppError::Io)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(AppError::Validation(format!(
            "git clone of `{}` failed: {stderr}",
            repo.url
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_github_repository_is_accepted() {
        for ok in [
            "https://github.com/acme/app",
            "https://github.com/acme/app.git",
            " https://github.com/acme/app/ ",
            "git@github.com:acme/my_app.v2.git",
        ] {
            assert!(parse_github_url(ok).is_ok(), "{ok}");
        }
        let parsed = parse_github_url("https://github.com/acme/app.git").unwrap();
        assert_eq!(
            (parsed.owner.as_str(), parsed.repo.as_str()),
            ("acme", "app")
        );
        for bad in [
            "https://gitlab.com/acme/app",
            "https://github.com.evil.io/acme/app",
            "https://github.com/acme",
            "https://github.com/acme/app/tree/main",
            "https://github.com/acme/..",
            "https://github.com/acme/-upload-pack=x",
            "file:///etc",
            "ext::sh -c touch% /tmp/pwned",
        ] {
            assert!(parse_github_url(bad).is_err(), "{bad}");
        }
        assert_eq!(
            default_clone_folder(Path::new("/Users/me"), &parsed),
            PathBuf::from("/Users/me/RushDino/app")
        );
    }

    #[test]
    fn project_folders_and_clone_targets_stay_clear_of_the_runtime_home() {
        let root = tempfile::tempdir().unwrap();
        let runtime_home = root.path().join("runtime");
        let nested = runtime_home.join("nested");
        let user_home = root.path().join("home");
        let project = user_home.join("project");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&project).unwrap();

        for path in [root.path(), &runtime_home, &nested, &user_home] {
            assert!(
                validate_folder(path.to_str().unwrap(), &runtime_home, Some(&user_home)).is_err(),
                "accepted {path:?}"
            );
        }
        // A parent of the user's home, with the runtime home elsewhere, would open all of home.
        let elsewhere = root.path().join("elsewhere/runtime");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(
            validate_folder(root.path().to_str().unwrap(), &elsewhere, Some(&user_home)).is_err()
        );
        assert!(validate_folder(".", &runtime_home, Some(&user_home)).is_err());
        assert_eq!(
            validate_folder("~/project", &runtime_home, Some(&user_home)).unwrap(),
            project.canonicalize().unwrap()
        );

        let repo = parse_github_url("https://github.com/acme/app").unwrap();
        let into_runtime = runtime_home.join("new/app");
        assert!(clone_target(
            &repo,
            into_runtime.to_str(),
            &runtime_home,
            Some(&user_home)
        )
        .is_err());
        assert!(
            clone_target(&repo, Some("relative/app"), &runtime_home, Some(&user_home)).is_err()
        );
        assert_eq!(
            clone_target(&repo, None, &runtime_home, Some(&user_home)).unwrap(),
            user_home.canonicalize().unwrap().join("RushDino/app")
        );
    }
}
