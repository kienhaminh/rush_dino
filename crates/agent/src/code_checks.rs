//! Which format, type, lint, build and test commands verify code in a folder, and the
//! once-per-folder reminder an agent gets after changing code (ADR 0058).
use std::{
    cell::RefCell,
    collections::HashSet,
    future::Future,
    path::{Path, PathBuf},
};

use serde::Serialize;

use rushdino_common::{AppError, Result};

/// A fast check gives feedback in seconds to a minute (format, type check, lint, focused
/// tests); a full one covers the whole project (every test, a build).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckKind {
    Fast,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    pub command: String,
    pub cwd: PathBuf,
    pub kind: CheckKind,
    /// The file the check came from: an instructions file or a manifest.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectChecks {
    /// The folder asked about.
    pub dir: PathBuf,
    /// The nearest folder at or above `dir` holding a project marker; `dir` when none does.
    pub root: PathBuf,
    /// `instructions` when the repository's own instructions name the commands,
    /// `detected` when they come from manifests, `none` when nothing was found.
    pub origin: &'static str,
    /// Fast checks first, each group in discovery order.
    pub checks: Vec<Check>,
}

impl ProjectChecks {
    pub fn fast(&self) -> impl Iterator<Item = &Check> {
        self.checks
            .iter()
            .filter(|check| check.kind == CheckKind::Fast)
    }
}

/// Files whose presence makes a folder a project root.
const MARKERS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "setup.cfg",
    "setup.py",
    "pytest.ini",
    "go.mod",
    "Makefile",
    "makefile",
    "GNUmakefile",
    "justfile",
    "Justfile",
    ".justfile",
];

/// Repository instructions scanned for verification commands, in order of preference.
const INSTRUCTION_FILES: &[&str] = &["AGENTS.md", "agents.md", "CLAUDE.md", "CONTRIBUTING.md"];

/// Instruction commands kept per repository.
const MAX_INSTRUCTION_COMMANDS: usize = 12;

/// The checks for `dir`: the commands its repository's instructions name under a
/// verification, test or check heading when there are any, otherwise the commands its
/// manifests imply. Reads a few small files; runs nothing.
pub fn detect(dir: &Path) -> Result<ProjectChecks> {
    let dir = dir.canonicalize().map_err(|error| {
        AppError::Validation(format!("{} is not a folder: {error}", dir.display()))
    })?;
    if !dir.is_dir() {
        return Err(AppError::Validation(format!(
            "{} is not a folder",
            dir.display()
        )));
    }
    let repo = ancestors_with(&dir, None, |d| d.join(".git").exists()).next();
    let bound = repo.as_deref();
    let root = ancestors_with(&dir, bound, has_marker)
        .next()
        .unwrap_or_else(|| dir.clone());

    let mut instruction_dirs = vec![root.clone()];
    if let Some(repo) = &repo {
        if repo != &root {
            instruction_dirs.push(repo.clone());
        }
    }
    let mut checks = Vec::new();
    for folder in &instruction_dirs {
        if let Some(name) = INSTRUCTION_FILES
            .iter()
            .find(|name| folder.join(name).is_file())
        {
            let text = std::fs::read_to_string(folder.join(name)).unwrap_or_default();
            for command in instruction_commands(&text) {
                checks.push(Check {
                    name: command_name(&command),
                    kind: command_kind(&command),
                    command,
                    cwd: folder.clone(),
                    source: (*name).to_owned(),
                });
            }
        }
    }
    let origin = if checks.is_empty() {
        detect_manifests(&root, bound, &mut checks);
        if checks.is_empty() {
            "none"
        } else {
            "detected"
        }
    } else {
        checks.truncate(MAX_INSTRUCTION_COMMANDS);
        "instructions"
    };
    let mut seen = HashSet::new();
    checks.retain(|check| seen.insert((check.command.clone(), check.cwd.clone())));
    checks.sort_by_key(|check| check.kind == CheckKind::Full);
    Ok(ProjectChecks {
        dir,
        root,
        origin,
        checks,
    })
}

/// `start` and its ancestors up to and including `bound` (to the filesystem root
/// without one) that satisfy `keep`, nearest first.
fn ancestors_with<'a>(
    start: &'a Path,
    bound: Option<&'a Path>,
    keep: impl Fn(&Path) -> bool + 'a,
) -> impl Iterator<Item = PathBuf> + 'a {
    let mut done = false;
    start
        .ancestors()
        .take_while(move |dir| {
            if done {
                return false;
            }
            done = bound.is_some_and(|bound| *dir == bound);
            true
        })
        .filter(move |dir| keep(dir))
        .map(Path::to_path_buf)
}

fn has_marker(dir: &Path) -> bool {
    MARKERS.iter().any(|name| dir.join(name).is_file())
}

fn first_file(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// Shell commands in fenced blocks under a heading that mentions verification, tests,
/// checks or lint. Prose is not parsed.
pub fn instruction_commands(markdown: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut relevant = false;
    let mut fence: Option<(String, bool)> = None;
    let mut pending = String::new();
    for raw in markdown.lines() {
        let line = raw.trim();
        if let Some((marker, take)) = &fence {
            let closes = line.starts_with(marker.as_str())
                && line.trim_start_matches(['`', '~']).trim().is_empty();
            if closes {
                fence = None;
                pending.clear();
                continue;
            }
            if !*take {
                continue;
            }
            let line = line.strip_prefix("$ ").unwrap_or(line);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(start) = line.strip_suffix('\\') {
                pending.push_str(start.trim_end());
                pending.push(' ');
                continue;
            }
            pending.push_str(line);
            commands.push(std::mem::take(&mut pending));
            continue;
        }
        if let Some(heading) = line.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').to_lowercase();
            relevant = ["verif", "test", "check", "lint"]
                .iter()
                .any(|word| heading.contains(word));
            continue;
        }
        for marker in ["```", "~~~"] {
            if let Some(info) = line.strip_prefix(marker) {
                let info = info.trim_start_matches(marker.chars().next().unwrap_or('`'));
                let lang = info.split_whitespace().next().unwrap_or("").to_lowercase();
                let shell = matches!(
                    lang.as_str(),
                    "" | "sh" | "bash" | "shell" | "console" | "zsh" | "sh-session"
                );
                let opener: String = line
                    .chars()
                    .take_while(|c| *c == '`' || *c == '~')
                    .collect();
                fence = Some((opener, relevant && shell));
                break;
            }
        }
    }
    commands
}

/// The tool and its subcommand: `cargo clippy`, `bun run lint`, `make test`.
fn command_name(command: &str) -> String {
    let words: Vec<&str> = command.split_whitespace().collect();
    let take = match words.as_slice() {
        [_, "run" | "exec", ..] => 3,
        _ => 2,
    };
    words
        .iter()
        .take(take)
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

fn command_kind(command: &str) -> CheckKind {
    let fast = [
        "fmt",
        "format",
        "lint",
        "clippy",
        "check",
        "typecheck",
        "tsc",
        "vet",
        "ruff",
        "mypy",
        "eslint",
        "prettier",
        "black",
    ];
    if fast.iter().any(|word| command.contains(word)) {
        CheckKind::Fast
    } else {
        CheckKind::Full
    }
}

fn push(
    checks: &mut Vec<Check>,
    name: &str,
    command: String,
    cwd: &Path,
    kind: CheckKind,
    source: &str,
) {
    checks.push(Check {
        name: name.to_owned(),
        command,
        cwd: cwd.to_path_buf(),
        kind,
        source: source.to_owned(),
    });
}

/// Manifests in `root` itself; a Cargo workspace and a JavaScript lockfile are looked for
/// above it, up to `bound`.
fn detect_manifests(root: &Path, bound: Option<&Path>, checks: &mut Vec<Check>) {
    if let Some(manifest) = first_file(root, &["Cargo.toml"]) {
        cargo_checks(&manifest, bound, checks);
    }
    if let Some(manifest) = first_file(root, &["package.json"]) {
        node_checks(&manifest, bound, checks);
    }
    if let Some(manifest) = first_file(
        root,
        &[
            "pyproject.toml",
            "setup.cfg",
            "pytest.ini",
            "tox.ini",
            "setup.py",
        ],
    ) {
        python_checks(&manifest, checks);
    }
    if let Some(manifest) = first_file(root, &["go.mod"]) {
        let cwd = manifest.parent().unwrap_or(root);
        use CheckKind::{Fast, Full};
        push(
            checks,
            "gofmt",
            "test -z \"$(gofmt -l .)\"".into(),
            cwd,
            Fast,
            "go.mod",
        );
        push(checks, "go vet", "go vet ./...".into(), cwd, Fast, "go.mod");
        push(
            checks,
            "go test",
            "go test ./...".into(),
            cwd,
            Full,
            "go.mod",
        );
    }
    if let Some(makefile) = first_file(root, &["Makefile", "makefile", "GNUmakefile"]) {
        let text = std::fs::read_to_string(&makefile).unwrap_or_default();
        target_checks(&makefile, "make", &make_targets(&text), checks);
    }
    if let Some(justfile) = first_file(root, &["justfile", "Justfile", ".justfile"]) {
        let text = std::fs::read_to_string(&justfile).unwrap_or_default();
        target_checks(&justfile, "just", &just_recipes(&text), checks);
    }
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

fn cargo_checks(manifest: &Path, bound: Option<&Path>, checks: &mut Vec<Check>) {
    use CheckKind::{Fast, Full};
    let Some(package_dir) = manifest.parent() else {
        return;
    };
    let package = read_toml(manifest).unwrap_or_default();
    let workspace = ancestors_with(package_dir, bound, |dir| {
        read_toml(&dir.join("Cargo.toml")).is_some_and(|toml| toml.contains_key("workspace"))
    })
    .next();
    let source = "Cargo.toml";
    match workspace {
        Some(ws) => {
            push(
                checks,
                "cargo fmt",
                "cargo fmt --all -- --check".into(),
                &ws,
                Fast,
                source,
            );
            push(
                checks,
                "cargo check",
                "cargo check --workspace --all-targets".into(),
                &ws,
                Fast,
                source,
            );
            push(
                checks,
                "cargo clippy",
                "cargo clippy --workspace --all-targets -- -D warnings".into(),
                &ws,
                Fast,
                source,
            );
            let name = package
                .get("package")
                .and_then(|p| p.get("name"))
                .and_then(toml::Value::as_str);
            if let (Some(name), true) = (name, package_dir != ws) {
                push(
                    checks,
                    "cargo test (package)",
                    format!("cargo test -p {name}"),
                    &ws,
                    Fast,
                    source,
                );
            }
            push(
                checks,
                "cargo test",
                "cargo test --workspace".into(),
                &ws,
                Full,
                source,
            );
        }
        None => {
            let cwd = package_dir;
            push(
                checks,
                "cargo fmt",
                "cargo fmt -- --check".into(),
                cwd,
                Fast,
                source,
            );
            push(
                checks,
                "cargo check",
                "cargo check --all-targets".into(),
                cwd,
                Fast,
                source,
            );
            push(
                checks,
                "cargo clippy",
                "cargo clippy --all-targets -- -D warnings".into(),
                cwd,
                Fast,
                source,
            );
            push(checks, "cargo test", "cargo test".into(), cwd, Full, source);
        }
    }
}

/// The package manager a JavaScript package uses: its `packageManager` field, else the
/// nearest lockfile, else npm.
fn package_manager(package: &serde_json::Value, dir: &Path, bound: Option<&Path>) -> &'static str {
    let named = package["packageManager"].as_str().unwrap_or("");
    for pm in ["bun", "pnpm", "yarn", "npm"] {
        if named.starts_with(pm) {
            return pm;
        }
    }
    const LOCKS: &[(&str, &str)] = &[
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("package-lock.json", "npm"),
    ];
    ancestors_with(dir, bound, |d| {
        LOCKS.iter().any(|(lock, _)| d.join(lock).is_file())
    })
    .next()
    .and_then(|d| {
        LOCKS
            .iter()
            .find(|(lock, _)| d.join(lock).is_file())
            .map(|(_, pm)| *pm)
    })
    .unwrap_or("npm")
}

fn node_checks(manifest: &Path, bound: Option<&Path>, checks: &mut Vec<Check>) {
    use CheckKind::{Fast, Full};
    let Some(dir) = manifest.parent() else {
        return;
    };
    let package: serde_json::Value = std::fs::read_to_string(manifest)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let pm = package_manager(&package, dir, bound);
    let scripts = package["scripts"].as_object().cloned().unwrap_or_default();
    let script = |names: &'static [&'static str]| {
        names
            .iter()
            .find(|name| scripts.contains_key(**name))
            .copied()
    };
    let source = "package.json";
    let wanted: [(&str, &'static [&'static str], CheckKind); 6] = [
        (
            "format check",
            &[
                "format:check",
                "fmt:check",
                "check:format",
                "prettier:check",
            ],
            Fast,
        ),
        (
            "typecheck",
            &["typecheck", "type-check", "check-types", "tsc"],
            Fast,
        ),
        ("lint", &["lint"], Fast),
        ("check", &["check"], Fast),
        ("test", &["test"], Full),
        ("build", &["build"], Full),
    ];
    for (name, names, kind) in wanted {
        if let Some(found) = script(names) {
            push(checks, name, format!("{pm} run {found}"), dir, kind, source);
        } else if name == "typecheck" && dir.join("tsconfig.json").is_file() {
            let exec = match pm {
                "bun" => "bunx",
                "pnpm" => "pnpm exec",
                "yarn" => "yarn",
                _ => "npx",
            };
            push(
                checks,
                name,
                format!("{exec} tsc --noEmit"),
                dir,
                kind,
                "tsconfig.json",
            );
        }
    }
}

fn python_checks(manifest: &Path, checks: &mut Vec<Check>) {
    use CheckKind::{Fast, Full};
    let Some(dir) = manifest.parent() else {
        return;
    };
    let source = manifest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("pyproject.toml")
        .to_owned();
    let run = if dir.join("uv.lock").is_file() {
        "uv run "
    } else if dir.join("poetry.lock").is_file() {
        "poetry run "
    } else {
        ""
    };
    let pyproject = read_toml(&dir.join("pyproject.toml")).unwrap_or_default();
    let tool = pyproject
        .get("tool")
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default();
    let contains = |file: &str, needle: &str| {
        std::fs::read_to_string(dir.join(file)).is_ok_and(|text| text.contains(needle))
    };
    if tool.contains_key("ruff")
        || dir.join("ruff.toml").is_file()
        || dir.join(".ruff.toml").is_file()
    {
        push(
            checks,
            "ruff",
            format!("{run}ruff check ."),
            dir,
            Fast,
            &source,
        );
    }
    if tool.contains_key("black") {
        push(
            checks,
            "black",
            format!("{run}black --check ."),
            dir,
            Fast,
            &source,
        );
    }
    if tool.contains_key("mypy") || dir.join("mypy.ini").is_file() {
        push(checks, "mypy", format!("{run}mypy ."), dir, Fast, &source);
    }
    let pytest = tool.contains_key("pytest")
        || dir.join("pytest.ini").is_file()
        || dir.join("conftest.py").is_file()
        || dir.join("tests").is_dir()
        || contains("setup.cfg", "[tool:pytest]")
        || contains("tox.ini", "[pytest]");
    if pytest {
        push(checks, "pytest", format!("{run}pytest"), dir, Full, &source);
    }
}

/// Target names a Makefile defines: `name:` at the start of a line, not `name :=`.
pub fn make_targets(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.starts_with(['\t', ' ', '#', '.']))
        .filter_map(|line| {
            let (names, rest) = line.split_once(':')?;
            if rest.starts_with('=') || names.contains('=') {
                return None;
            }
            Some(
                names
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
        })
        .flatten()
        .collect()
}

/// Recipe names a justfile defines: `name args...:` at the start of a line, not `name :=`.
pub fn just_recipes(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.starts_with(['\t', ' ', '#', '[']))
        .filter_map(|line| {
            let (head, rest) = line.split_once(':')?;
            if rest.starts_with('=') {
                return None;
            }
            let name = head.split_whitespace().next()?.trim_start_matches('@');
            (!name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_'))
            .then(|| name.to_owned())
        })
        .collect()
}

fn target_checks(file: &Path, tool: &str, targets: &[String], checks: &mut Vec<Check>) {
    use CheckKind::{Fast, Full};
    let Some(dir) = file.parent() else {
        return;
    };
    let source = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(tool)
        .to_owned();
    let wanted: [(&str, CheckKind); 7] = [
        ("fmt-check", Fast),
        ("format-check", Fast),
        ("typecheck", Fast),
        ("lint", Fast),
        ("check", Fast),
        ("test", Full),
        ("verify", Full),
    ];
    for (target, kind) in wanted {
        if targets.iter().any(|t| t == target) {
            push(
                checks,
                &format!("{tool} {target}"),
                format!("{tool} {target}"),
                dir,
                kind,
                &source,
            );
        }
    }
}

/// Source files and the manifests that change how they build. Documentation, data,
/// configuration and lockfiles are not code.
pub fn is_code_file(path: &Path) -> bool {
    const EXTENSIONS: &[&str] = &[
        "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "vue", "svelte", "py", "pyi",
        "go", "java", "kt", "kts", "scala", "swift", "m", "mm", "c", "h", "cc", "cpp", "cxx",
        "hpp", "hh", "cs", "fs", "rb", "php", "ex", "exs", "erl", "hs", "ml", "dart", "lua", "zig",
        "sh", "bash", "zsh", "sql",
    ];
    const MANIFESTS: &[&str] = &[
        "Cargo.toml",
        "package.json",
        "tsconfig.json",
        "pyproject.toml",
        "setup.py",
        "setup.cfg",
        "go.mod",
        "Makefile",
        "makefile",
        "GNUmakefile",
        "justfile",
        "Justfile",
    ];
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    MANIFESTS.contains(&name)
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| EXTENSIONS.contains(&ext))
}

tokio::task_local! {
    static CHANGED: RefCell<Vec<PathBuf>>;
}

/// Runs `future`, collecting the files `edit` and `write` changed inside it.
pub fn recording_changes<F: Future>(future: F) -> impl Future<Output = (F::Output, Vec<PathBuf>)> {
    CHANGED.scope(RefCell::new(Vec::new()), async move {
        let output = future.await;
        (output, CHANGED.with(|changed| changed.take()))
    })
}

/// Records a file `edit` or `write` changed; nothing outside [`recording_changes`].
pub(crate) fn record_change(path: &Path) {
    let _ = CHANGED.try_with(|changed| changed.borrow_mut().push(path.to_path_buf()));
}

/// Fast checks listed per folder in a reminder.
const REMINDER_CHECKS: usize = 5;

/// The turn's verification reminders: each project root is named at most once per turn.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct VerifyReminders {
    /// Folders of changed files already looked at, so a later edit there detects nothing.
    seen: HashSet<PathBuf>,
    noted: HashSet<PathBuf>,
}

impl VerifyReminders {
    /// The reminder for code among `changed` in folders not yet reminded of this turn, or
    /// `None` when nothing new changed or no checks were found.
    pub fn note_for(&mut self, changed: &[PathBuf]) -> Option<String> {
        let mut sections = Vec::new();
        for file in changed.iter().filter(|file| is_code_file(file)) {
            let Some(dir) = file.parent() else {
                continue;
            };
            if !self.seen.insert(dir.to_path_buf()) {
                continue;
            }
            let Ok(found) = detect(dir) else {
                continue;
            };
            if !self.noted.insert(found.root.clone()) || found.checks.is_empty() {
                continue;
            }
            let fast: Vec<&Check> = found.fast().collect();
            let listed: Vec<&Check> = if fast.is_empty() {
                found.checks.iter().collect()
            } else {
                fast
            };
            let lines: Vec<String> = listed
                .iter()
                .take(REMINDER_CHECKS)
                .map(|check| format!("- `{}` (in {})", check.command, check.cwd.display()))
                .collect();
            let from = if found.origin == "instructions" {
                format!(" (from {})", listed[0].source)
            } else {
                String::new()
            };
            sections.push(format!(
                "Changed code in {}. Verify with{from}:\n{}",
                found.root.display(),
                lines.join("\n")
            ));
        }
        if sections.is_empty() {
            return None;
        }
        Some(format!(
            "[runtime context — ephemeral]\n## Verify the change\n{}\n\
             Run these before reporting done, read any failure and fix it, then run them again. \
             `rushdino project checks --dir <folder>` lists the full suite. If a check cannot \
             pass, say which one and why.",
            sections.join("\n\n")
        ))
    }
}

#[cfg(test)]
#[path = "code_checks_tests.rs"]
mod tests;
