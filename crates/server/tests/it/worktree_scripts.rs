//! E2E for `scripts/worktree/*.sh` on a disposable repository.
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{json, Value};

fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/worktree")
        .join(name)
}

struct Repo {
    _home: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
    events: Vec<Value>,
}

impl Repo {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("home");
        let home_path = home.path().canonicalize().expect("canonical home");
        let root = home_path.join("project");
        std::fs::create_dir_all(&root).expect("project");
        let repo = Self {
            _home: home,
            home: home_path,
            root,
            events: Vec::new(),
        };
        repo.git(&repo.root, &["init", "--quiet", "--initial-branch=dev"]);
        std::fs::write(
            repo.root.join(".gitignore"),
            ".env\n.cargo/\nsetup-ran\nport.txt\nfail-setup\n",
        )
        .expect("gitignore");
        std::fs::write(repo.root.join(".worktreeinclude"), ".env\n.cargo/\n").expect("include");
        std::fs::write(repo.root.join("README.md"), "demo\n").expect("readme");
        let hooks = repo.root.join(".rushdino/hooks");
        std::fs::create_dir_all(&hooks).expect("hooks");
        let hook = hooks.join("worktree-setup");
        std::fs::write(
            &hook,
            "#!/bin/sh\n[ -e \"$RUSHDINO_WORKTREE_SOURCE/fail-setup\" ] && exit 3\nprintf '%s\\n' \"$RUSHDINO_WORKTREE_SOURCE\" > setup-ran\n",
        )
        .expect("hook");
        Command::new("chmod")
            .arg("+x")
            .arg(&hook)
            .status()
            .expect("chmod");
        repo.git(&repo.root, &["add", "-A"]);
        repo.git(&repo.root, &["commit", "--quiet", "-m", "init"]);
        std::fs::write(repo.root.join(".env"), "SECRET=local\n").expect("env");
        std::fs::create_dir_all(repo.root.join(".cargo")).expect("cargo dir");
        std::fs::write(repo.root.join(".cargo/config.toml"), "[build]\n").expect("cargo config");
        repo
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>, dir: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(dir)
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid");
        command
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let output = self.command("git", dir).args(args).output().expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn run(&mut self, dir: &Path, name: &str, args: &[&str]) -> Output {
        let output = self
            .command(script(name), dir)
            .args(args)
            .output()
            .expect("run script");
        self.events.push(json!({
            "script": name,
            "args": args,
            "status": output.status.code(),
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr),
        }));
        output
    }

    fn ok(&mut self, name: &str, args: &[&str]) -> String {
        let root = self.root.clone();
        let output = self.run(&root, name, args);
        assert!(
            output.status.success(),
            "{name} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn create(&mut self, branch: &str) -> PathBuf {
        let stdout = self.ok("create.sh", &[branch]);
        PathBuf::from(
            stdout
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .expect("path"),
        )
    }

    fn commit_in(&self, worktree: &Path, file: &str) {
        std::fs::write(worktree.join(file), file).expect("write file");
        self.git(worktree, &["add", file]);
        self.git(worktree, &["commit", "--quiet", "-m", file]);
    }

    fn save_evidence(&self, test: &str) {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("worktree_scripts")
            .join(test);
        std::fs::create_dir_all(&dir).expect("evidence dir");
        let artifact = json!({
            "test": test,
            "repository": "disposable git repo in a tempdir",
            "events": self.events,
            "replay": format!("cargo test -p rushdino-server --test it worktree_scripts::{test}"),
        });
        std::fs::write(
            dir.join("evidence.json"),
            serde_json::to_vec_pretty(&artifact).expect("serialize"),
        )
        .expect("write evidence");
    }
}

#[test]
fn create_copies_included_files_runs_the_setup_hook_and_reopens_by_branch() {
    let mut repo = Repo::new();
    let path = repo.create("feat/demo");

    assert_eq!(path, repo.root.join(".rushdino/worktrees/feat-demo"));
    assert_eq!(
        repo.git(&path, &["symbolic-ref", "--short", "HEAD"]),
        "feat/demo"
    );
    assert_eq!(
        std::fs::read_to_string(path.join(".env")).expect("copied .env"),
        "SECRET=local\n"
    );
    assert!(path.join(".cargo/config.toml").is_file());
    assert_eq!(
        std::fs::read_to_string(path.join("setup-ran"))
            .expect("hook ran")
            .trim(),
        repo.root.to_string_lossy()
    );
    assert_eq!(repo.git(&repo.root, &["status", "--porcelain"]), "");

    std::fs::write(path.join("work.txt"), "in progress").expect("work");
    let again = repo.create("feat/demo");
    assert_eq!(again, path);
    assert!(path.join("work.txt").is_file(), "reopening keeps work");

    let inside = repo.run(&path, "create.sh", &["feat/nested"]);
    assert!(inside.status.success());
    let nested = String::from_utf8_lossy(&inside.stdout);
    assert_eq!(
        nested.trim(),
        repo.root
            .join(".rushdino/worktrees/feat-nested")
            .to_string_lossy(),
        "run from a worktree, it still creates beside the others"
    );
    assert!(
        !repo
            .root
            .join(".rushdino/worktrees/feat-nested/.rushdino/worktrees")
            .exists(),
        "included files are not copied out of sibling worktrees"
    );

    let refused = repo.run(&repo.root.clone(), "create.sh", &["-x"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("not a valid branch name"));

    let full = repo.run(&repo.root.clone(), "create.sh", &["feat/third"]);
    assert!(!full.status.success(), "a third linked worktree is refused");
    assert!(String::from_utf8_lossy(&full.stderr).contains("two linked worktrees already exist"));
    repo.ok("remove.sh", &["feat/nested", "--confirm-disposable"]);

    let first = repo.git(&repo.root, &["rev-parse", "HEAD"]);
    repo.git(
        &repo.root,
        &["commit", "--quiet", "--allow-empty", "-m", "later"],
    );
    let based = repo.ok("create.sh", &["feat/based", "--base", &first]);
    let based = PathBuf::from(based.trim());
    assert_eq!(
        repo.git(&based, &["rev-parse", "HEAD"]),
        first,
        "--base picks the start"
    );
    repo.save_evidence("create_copies_included_files_runs_the_setup_hook_and_reopens_by_branch");
}

#[test]
fn start_runs_a_launch_configuration_in_the_worktree_on_a_free_port() {
    let mut repo = Repo::new();
    let path = repo.create("feat/web");
    let busy = TcpListener::bind("127.0.0.1:0").expect("busy port");
    let busy_port = busy.local_addr().expect("addr").port();
    std::fs::create_dir_all(repo.root.join(".claude")).expect("claude dir");
    std::fs::write(
        repo.root.join(".claude/launch.json"),
        serde_json::to_vec(&json!({
            "version": "0.0.1",
            "configurations": [
                {
                    "name": "web",
                    "runtimeExecutable": "sh",
                    "runtimeArgs": ["-c", "echo \"$PORT $GREETING\" > port.txt"],
                    "port": busy_port,
                    "env": {"GREETING": "hi"}
                },
                {
                    "name": "hardcoded",
                    "runtimeExecutable": "sh",
                    "runtimeArgs": ["-c", format!("echo {busy_port} > hardcoded.txt")],
                    "port": busy_port
                },
                {
                    "name": "defaulted",
                    "runtimeExecutable": "sh",
                    "runtimeArgs": ["-c", format!("echo \"${{PORT:-{busy_port}}}\" > defaulted.txt")],
                    "port": busy_port
                },
                {
                    "name": "env-hardcoded",
                    "runtimeExecutable": "sh",
                    "runtimeArgs": ["-c", "echo \"$APP_PORT\" > env-hardcoded.txt"],
                    "port": busy_port,
                    "env": {"APP_PORT": busy_port.to_string()}
                },
                {
                    "name": "fixed",
                    "runtimeExecutable": "sh",
                    "runtimeArgs": ["-c", "true"],
                    "port": busy_port,
                    "autoPort": false
                }
            ]
        }))
        .expect("json"),
    )
    .expect("launch.json");

    let path_text = path.to_string_lossy().into_owned();
    repo.ok("start.sh", &["web", "--worktree", &path_text]);
    let written = std::fs::read_to_string(path.join("port.txt")).expect("service ran in worktree");
    let (port, greeting) = written.trim().split_once(' ').expect("port and env");
    assert_eq!(greeting, "hi");
    let port: u16 = port.parse().expect("numeric PORT");
    assert_ne!(port, busy_port, "a busy port is replaced");

    repo.ok("start.sh", &["defaulted", "--worktree", &path_text]);
    let defaulted: u16 = std::fs::read_to_string(path.join("defaulted.txt"))
        .expect("defaulted service ran")
        .trim()
        .parse()
        .expect("numeric PORT");
    assert_ne!(
        defaulted, busy_port,
        "a ${{PORT:-N}} default is not a hard-coded port"
    );

    let root = repo.root.clone();
    let env_hardcoded = repo.run(
        &root,
        "start.sh",
        &["env-hardcoded", "--worktree", &path_text],
    );
    assert!(
        !env_hardcoded.status.success(),
        "a busy port hard-coded in env is refused"
    );
    assert!(String::from_utf8_lossy(&env_hardcoded.stderr).contains("PORT"));
    assert!(!path.join("env-hardcoded.txt").exists(), "nothing ran");
    let fixed = repo.run(&root, "start.sh", &["fixed", "--worktree", &path_text]);
    assert!(
        !fixed.status.success(),
        "autoPort false refuses a busy port"
    );
    let hardcoded = repo.run(&root, "start.sh", &["hardcoded", "--worktree", &path_text]);
    assert!(
        !hardcoded.status.success(),
        "a hard-coded busy port is refused"
    );
    assert!(String::from_utf8_lossy(&hardcoded.stderr).contains("PORT"));
    assert!(!path.join("hardcoded.txt").exists(), "nothing ran");
    let missing = repo.run(&root, "start.sh", &["nope", "--worktree", &path_text]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no configuration 'nope'"));
    drop(busy);
    repo.save_evidence("start_runs_a_launch_configuration_in_the_worktree_on_a_free_port");
}

#[test]
fn gc_previews_and_remove_takes_only_confirmed_clean_script_worktrees() {
    let mut repo = Repo::new();
    let root = repo.root.clone();
    let branches = |repo: &Repo, names: &[&str]| {
        let mut args = vec!["branch", "--format=%(refname:short)", "--list"];
        args.extend(names);
        repo.git(&repo.root, &args)
    };
    let line = |status: &str, name: &str| {
        status
            .lines()
            .find(|l| l.starts_with(&format!("{name}\t")))
            .unwrap_or_else(|| panic!("{name} in status:\n{status}"))
            .to_owned()
    };

    // Two linked worktrees at a time: a merged one and an unmerged one.
    let merged = repo.create("feat/merged");
    repo.commit_in(&merged, "merged.txt");
    repo.git(
        &repo.root,
        &["merge", "--quiet", "--no-ff", "-m", "merge", "feat/merged"],
    );
    let open = repo.create("feat/open");
    repo.commit_in(&open, "open.txt");

    let status = repo.ok("status.sh", &[]);
    assert!(line(&status, "feat-merged").contains("clean\tmerged\tscripts"));
    assert!(line(&status, "feat-open").contains("clean\tunmerged\tscripts"));
    let against_head = repo.ok("status.sh", &["--into", "HEAD"]);
    assert!(
        against_head.contains("feat-open\tfeat/open\tclean\tunmerged"),
        "HEAD means the caller's checkout, not each worktree's own:\n{against_head}"
    );

    let preview = repo.ok("gc.sh", &[]);
    assert_eq!(preview.trim(), "feat-merged");
    assert!(merged.exists(), "gc only previews");

    let unconfirmed = repo.run(&root, "remove.sh", &["feat/merged"]);
    assert!(!unconfirmed.status.success());
    assert!(String::from_utf8_lossy(&unconfirmed.stderr).contains("--confirm-disposable"));
    assert!(merged.exists());
    repo.ok("remove.sh", &["feat/merged", "--confirm-disposable"]);
    assert!(!merged.exists());
    assert_eq!(branches(&repo, &["feat/merged"]), "feat/merged");

    let unmerged = repo.run(
        &root,
        "remove.sh",
        &["feat/open", "--confirm-disposable", "--delete-branch"],
    );
    assert!(
        !unmerged.status.success(),
        "unmerged branches are not deleted"
    );
    assert!(open.exists());
    repo.ok("remove.sh", &["feat/open", "--confirm-disposable"]);
    assert!(!open.exists());
    assert_eq!(branches(&repo, &["feat/open"]), "feat/open");

    // A dirty worktree and one nobody committed in yet.
    let dirty = repo.create("feat/dirty");
    std::fs::write(dirty.join("scratch.txt"), "unsaved").expect("dirty");
    let fresh = repo.create("feat/fresh");
    let status = repo.ok("status.sh", &[]);
    assert!(line(&status, "feat-dirty").contains("dirty"));
    assert!(
        line(&status, "feat-fresh").contains("clean\tnew\tscripts"),
        "a branch without commits of its own is new, not merged"
    );
    assert_eq!(repo.ok("gc.sh", &[]).trim(), "", "neither is offered");

    let refused = repo.run(&root, "remove.sh", &["feat-dirty", "--confirm-disposable"]);
    assert!(!refused.status.success(), "dirty worktrees are kept");
    assert!(dirty.join("scratch.txt").is_file());
    repo.ok(
        "remove.sh",
        &["feat-dirty", "--confirm-disposable", "--force"],
    );
    assert!(!dirty.exists());

    // A worktree these scripts did not create is listed but never removed.
    let foreign = repo.root.join(".rushdino/worktrees/abc123");
    repo.git(
        &repo.root,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "other/abc123",
            &foreign.to_string_lossy(),
        ],
    );
    assert!(line(&repo.ok("status.sh", &[]), "abc123").ends_with("server"));
    let refused = repo.run(&root, "remove.sh", &["abc123", "--confirm-disposable"]);
    assert!(!refused.status.success(), "not created by these scripts");
    assert!(foreign.exists() && fresh.exists());
    repo.git(
        &repo.root,
        &["worktree", "remove", &foreign.to_string_lossy()],
    );

    let side = repo.create("feat/side");
    repo.commit_in(&side, "side.txt");
    repo.git(&repo.root, &["branch", "integration", "feat/side"]);
    repo.ok(
        "remove.sh",
        &[
            "feat/side",
            "--confirm-disposable",
            "--delete-branch",
            "--into",
            "integration",
        ],
    );
    assert!(!side.exists());
    assert_eq!(
        branches(&repo, &["feat/side"]),
        "",
        "merged into --into, even though the main checkout's HEAD lacks it"
    );
    repo.save_evidence("gc_previews_and_remove_takes_only_confirmed_clean_script_worktrees");
}

#[test]
fn branches_sharing_a_directory_name_are_not_confused() {
    let mut repo = Repo::new();
    let path = repo.create("feat-a/b");
    let root = repo.root.clone();

    let create = repo.run(&root, "create.sh", &["feat/a-b"]);
    assert!(!create.status.success());
    assert!(String::from_utf8_lossy(&create.stderr).contains("already holds feat-a/b"));

    let remove = repo.run(
        &root,
        "remove.sh",
        &["feat/a-b", "--confirm-disposable", "--force"],
    );
    assert!(
        !remove.status.success(),
        "the directory holds another branch"
    );
    assert!(String::from_utf8_lossy(&remove.stderr).contains("holds feat-a/b"));
    assert!(path.exists());

    repo.ok("remove.sh", &["feat-a/b", "--confirm-disposable"]);
    assert!(!path.exists());
    repo.save_evidence("branches_sharing_a_directory_name_are_not_confused");
}

#[test]
fn a_failed_setup_reruns_when_the_worktree_is_reopened() {
    let mut repo = Repo::new();
    std::fs::write(repo.root.join("fail-setup"), "").expect("fail flag");
    let root = repo.root.clone();
    let failed = repo.run(&root, "create.sh", &["feat/setup"]);
    assert!(!failed.status.success(), "a failing hook fails create.sh");
    let path = repo.root.join(".rushdino/worktrees/feat-setup");
    assert!(!path.join("setup-ran").exists());

    let again = repo.run(&root, "create.sh", &["feat/setup"]);
    assert!(
        !again.status.success(),
        "reopening retries setup and still fails"
    );

    std::fs::remove_file(repo.root.join("fail-setup")).expect("clear flag");
    assert_eq!(repo.create("feat/setup"), path);
    assert!(path.join("setup-ran").is_file(), "setup ran on reopen");

    std::fs::remove_file(path.join("setup-ran")).expect("reset");
    repo.create("feat/setup");
    assert!(
        !path.join("setup-ran").exists(),
        "a finished setup is not repeated"
    );
    repo.save_evidence("a_failed_setup_reruns_when_the_worktree_is_reopened");
}
