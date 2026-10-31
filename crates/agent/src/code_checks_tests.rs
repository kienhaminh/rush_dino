use std::path::{Path, PathBuf};

use super::{detect, instruction_commands, is_code_file, CheckKind, VerifyReminders};

/// A repository fixture: a `.git` folder bounds the search, then `files`.
fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    for (path, content) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    dir
}

fn commands(dir: &Path) -> Vec<(String, CheckKind, PathBuf)> {
    detect(dir)
        .unwrap()
        .checks
        .into_iter()
        .map(|check| (check.command, check.kind, check.cwd))
        .collect()
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap()
}

#[test]
fn a_cargo_workspace_member_checks_the_workspace_and_tests_its_package_first() {
    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        (
            "crates/core/Cargo.toml",
            "[package]\nname = \"demo-core\"\n",
        ),
        ("crates/core/src/lib.rs", ""),
    ]);
    let root = canonical(dir.path());
    let found = detect(&dir.path().join("crates/core/src")).unwrap();
    assert_eq!(found.origin, "detected");
    assert_eq!(found.root, root.join("crates/core"));
    let listed: Vec<_> = found
        .checks
        .iter()
        .map(|c| (c.command.as_str(), c.kind, c.cwd.clone()))
        .collect();
    use CheckKind::{Fast, Full};
    assert_eq!(
        listed,
        vec![
            ("cargo fmt --all -- --check", Fast, root.clone()),
            ("cargo check --workspace --all-targets", Fast, root.clone()),
            (
                "cargo clippy --workspace --all-targets -- -D warnings",
                Fast,
                root.clone()
            ),
            ("cargo test -p demo-core", Fast, root.clone()),
            ("cargo test --workspace", Full, root.clone()),
        ]
    );
}

#[test]
fn a_single_crate_checks_itself() {
    let dir = repo(&[("Cargo.toml", "[package]\nname = \"solo\"\n")]);
    let listed: Vec<String> = commands(dir.path()).into_iter().map(|c| c.0).collect();
    assert_eq!(
        listed,
        [
            "cargo fmt -- --check",
            "cargo check --all-targets",
            "cargo clippy --all-targets -- -D warnings",
            "cargo test"
        ]
    );
}

#[test]
fn package_json_scripts_run_with_the_lockfile_package_manager() {
    let package = r#"{"scripts": {"test": "vitest run", "lint": "eslint .", "typecheck": "tsc -b", "build": "vite build", "dev": "vite"}}"#;
    let bun = repo(&[("web/package.json", package), ("bun.lock", "")]);
    let web = canonical(&bun.path().join("web"));
    use CheckKind::{Fast, Full};
    assert_eq!(
        commands(&bun.path().join("web")),
        vec![
            ("bun run typecheck".to_owned(), Fast, web.clone()),
            ("bun run lint".to_owned(), Fast, web.clone()),
            ("bun run test".to_owned(), Full, web.clone()),
            ("bun run build".to_owned(), Full, web.clone()),
        ]
    );

    let npm = repo(&[
        ("package.json", r#"{"scripts": {"test": "jest"}}"#),
        ("package-lock.json", "{}"),
        ("tsconfig.json", "{}"),
    ]);
    let listed: Vec<String> = commands(npm.path()).into_iter().map(|c| c.0).collect();
    assert_eq!(listed, ["npx tsc --noEmit", "npm run test"]);

    let pnpm = repo(&[(
        "package.json",
        r#"{"packageManager": "pnpm@9.1.0", "scripts": {"lint": "x"}}"#,
    )]);
    assert_eq!(commands(pnpm.path())[0].0, "pnpm run lint");
}

#[test]
fn python_projects_get_their_linters_and_pytest() {
    let dir = repo(&[
        (
            "pyproject.toml",
            "[project]\nname = \"app\"\n[tool.ruff]\nline-length = 100\n[tool.pytest.ini_options]\naddopts = \"-q\"\n",
        ),
        ("uv.lock", ""),
    ]);
    let listed: Vec<_> = commands(dir.path())
        .into_iter()
        .map(|c| (c.0, c.1))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("uv run ruff check .".to_owned(), CheckKind::Fast),
            ("uv run pytest".to_owned(), CheckKind::Full),
        ]
    );

    let plain = repo(&[("setup.cfg", "[tool:pytest]\ntestpaths = tests\n")]);
    assert_eq!(commands(plain.path())[0].0, "pytest");
}

#[test]
fn makefile_and_justfile_targets_and_go_modules_are_found() {
    let dir = repo(&[
        (
            "Makefile",
            ".PHONY: test lint\nCC := gcc\nlint:\n\tgolangci-lint run\ntest: build\n\tgo test ./...\nbuild:\n\tgo build\n",
        ),
        ("go.mod", "module example.com/app\n"),
    ]);
    let listed: Vec<String> = commands(dir.path()).into_iter().map(|c| c.0).collect();
    assert_eq!(
        listed,
        [
            "test -z \"$(gofmt -l .)\"",
            "go vet ./...",
            "make lint",
            "go test ./...",
            "make test"
        ]
    );

    let just = repo(&[(
        "justfile",
        "set shell := [\"bash\", \"-c\"]\nversion := \"1\"\n\ncheck:\n    cargo check\n\ntest filter=\"\":\n    cargo test {{filter}}\n",
    )]);
    let listed: Vec<String> = commands(just.path()).into_iter().map(|c| c.0).collect();
    assert_eq!(listed, ["just check", "just test"]);
}

#[test]
fn repository_instructions_win_over_manifests() {
    let agents = "# Repo\n\nUse Bun.\n\n```sh\nbun install\n```\n\n## Verification\n\nBefore pushing:\n\n```sh\n$ cargo clippy --workspace -- -D warnings\n# the unit tests\ncargo test \\\n  -p app\n```\n\n## Style\n\n```sh\nnot-a-check\n```\n";
    let dir = repo(&[
        ("AGENTS.md", agents),
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
    ]);
    let found = detect(dir.path()).unwrap();
    assert_eq!(found.origin, "instructions");
    let listed: Vec<_> = found
        .checks
        .iter()
        .map(|c| (c.command.as_str(), c.kind, c.source.as_str()))
        .collect();
    assert_eq!(
        listed,
        vec![
            (
                "cargo clippy --workspace -- -D warnings",
                CheckKind::Fast,
                "AGENTS.md"
            ),
            ("cargo test -p app", CheckKind::Full, "AGENTS.md"),
        ]
    );
}

#[test]
fn instruction_scan_reads_only_shell_fences_under_check_headings() {
    let text = "## Testing\n\n  ```bash\n  pytest -x\n  ```\n\n```python\nprint('no')\n```\n\n### Lint checks\n~~~\nruff check .\n~~~\n## Setup\n```\nmake install\n```\n";
    assert_eq!(instruction_commands(text), ["pytest -x", "ruff check ."]);
    assert!(instruction_commands("# Notes\nRun `cargo test` before pushing.\n").is_empty());
}

#[test]
fn a_folder_with_nothing_to_check_reports_none_and_a_missing_folder_is_refused() {
    let dir = repo(&[("notes.md", "# Notes\n")]);
    let found = detect(dir.path()).unwrap();
    assert_eq!(found.origin, "none");
    assert!(found.checks.is_empty());
    assert_eq!(found.root, canonical(dir.path()));

    let missing = detect(&dir.path().join("nope")).unwrap_err().to_string();
    assert!(missing.contains("is not a folder"), "{missing}");
}

#[test]
fn code_files_are_sources_and_build_manifests_not_docs_or_data() {
    for path in [
        "src/lib.rs",
        "web/src/App.tsx",
        "app/models.py",
        "main.go",
        "Cargo.toml",
        "package.json",
        "Makefile",
        "migrations/1_init.sql",
    ] {
        assert!(is_code_file(Path::new(path)), "{path}");
    }
    for path in [
        "README.md",
        "docs/adr/runtime.md",
        "config.toml",
        "data.json",
        "notes.txt",
        "Cargo.lock",
        "logo.png",
    ] {
        assert!(!is_code_file(Path::new(path)), "{path}");
    }
}

#[test]
fn the_reminder_names_each_folder_once_per_turn_and_only_for_code() {
    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        (
            "crates/core/Cargo.toml",
            "[package]\nname = \"demo-core\"\n",
        ),
        ("crates/core/src/lib.rs", ""),
        ("crates/core/src/more.rs", ""),
        ("crates/core/README.md", ""),
        ("web/package.json", r#"{"scripts": {"lint": "eslint ."}}"#),
        ("web/src/App.tsx", ""),
    ]);
    let root = canonical(dir.path());
    let mut reminders = VerifyReminders::default();

    assert_eq!(
        reminders.note_for(&[root.join("crates/core/README.md")]),
        None,
        "docs-only edits get no reminder"
    );
    let note = reminders
        .note_for(&[root.join("crates/core/src/lib.rs")])
        .expect("a reminder for Rust code");
    assert!(
        note.starts_with("[runtime context — ephemeral]\n## Verify the change\n"),
        "{note}"
    );
    assert!(
        note.contains(&format!(
            "Changed code in {}",
            root.join("crates/core").display()
        )),
        "{note}"
    );
    assert!(note.contains("- `cargo test -p demo-core`"), "{note}");
    assert!(
        !note.contains("cargo test --workspace"),
        "only fast checks: {note}"
    );
    assert!(note.contains("read any failure and fix it"), "{note}");

    assert_eq!(
        reminders.note_for(&[
            root.join("crates/core/src/more.rs"),
            root.join("crates/core/src/lib.rs")
        ]),
        None,
        "the same folder is not named twice in a turn"
    );
    let web = reminders
        .note_for(&[root.join("web/src/App.tsx")])
        .expect("another folder gets its own reminder");
    assert!(web.contains("- `npm run lint`"), "{web}");
    assert!(!web.contains("cargo"), "{web}");

    let bare = repo(&[("script.py", "")]);
    assert_eq!(
        VerifyReminders::default().note_for(&[canonical(bare.path()).join("script.py")]),
        None,
        "no checks found, no reminder"
    );
}
