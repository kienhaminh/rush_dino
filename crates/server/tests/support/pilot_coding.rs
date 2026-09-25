#![allow(dead_code)]

//! Real Git and subprocess fixtures for the coding lifecycle public-seam tests.

use crate::{fixture, planning, probes};
use axum::http::StatusCode;
use rushdino_common::{
    orchestration::{FakeProbeConfig, ProbeClass, ProbeTask},
    AppConfig, PilotApprovedTest,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};

const CODE_BRANCH: &str = r##"
if args == ["--rushdino-code-v1"]:
    clean_env = (
        os.environ.get("XDG_CONFIG_HOME")
        and os.environ.get("XDG_CONFIG_HOME") != os.environ.get("HOME")
        and os.environ.get("PATH") == "/usr/bin"
        and "RUSHDINO_HOME" not in os.environ
        and "RUSHDINO_PROBE_PARENT_SENTINEL" not in os.environ
    )
    root = Path(request.get("workspaceRoot", "")).resolve()
    if not clean_env or request.get("protocolVersion") != 1 or root != Path.cwd().resolve():
        sys.exit(31)
    with (home / "code-invocations.jsonl").open("a", encoding="utf-8") as log:
        log.write(json.dumps({"cwd": str(Path.cwd().resolve()), "workspaceRoot": str(root),
                              "baseCommit": request.get("baseCommit"), "workId": request.get("workId"),
                              "revisionId": request.get("revisionId"), "runId": request.get("runId"),
                              "attemptId": request.get("attemptId"), "nodeId": request.get("nodeId"),
                              "editablePaths": request.get("editablePaths"), "inputs": request.get("inputs")}) + "\n")
    if mode == "fixture-code-hold-tree":
        (home / "code-started").write_text(str(os.getpid()), encoding="utf-8")
        child = os.fork()
        if child == 0:
            quiet = os.open(os.devnull, os.O_RDWR)
            for fd in (0, 1, 2):
                os.dup2(quiet, fd)
            (home / "code-descendant.pid").write_text(str(os.getpid()), encoding="utf-8")
            time.sleep(30)
            os._exit(0)
        deadline = time.monotonic() + 30
        while not (home / "code-release").exists() and time.monotonic() < deadline:
            time.sleep(0.01)
    elif mode == "fixture-code-hold":
        (home / "code-started").write_text(str(os.getpid()), encoding="utf-8")
        deadline = time.monotonic() + 30
        while not (home / "code-release").exists() and time.monotonic() < deadline:
            time.sleep(0.01)
    else:
        src = root / "src"
        tests = root / "tests"
        src.mkdir(parents=True, exist_ok=True)
        tests.mkdir(parents=True, exist_ok=True)
        if mode == "fixture-code-scope-path":
            (root / "outside.txt").write_text("outside allowed roots\n", encoding="utf-8")
        elif mode == "fixture-code-symlink-escape":
            os.symlink("../../outside.txt", src / "escape-link.rs")
        else:
            (src / "main.rs").write_text("fn main() { println!(\"candidate\"); }\n", encoding="utf-8")
            (src / "remove.rs").unlink(missing_ok=True)
            mode_file = src / "mode.rs"
            mode_file.write_text("pub fn executable() {}\n", encoding="utf-8")
            mode_file.chmod(0o755)
            (src / "new.rs").write_text("pub fn added() {}\n", encoding="utf-8")
            (src / "safe-link.rs").unlink(missing_ok=True)
            os.symlink("target.rs", src / "safe-link.rs")
            (src / "target.rs").write_text("pub const TARGET: bool = true;\n", encoding="utf-8")
            (src / ".env").write_text("PILOT_SECRET=must-not-archive\n", encoding="utf-8")
            cache = src / "target" / "cache"
            cache.mkdir(parents=True, exist_ok=True)
            (cache / "generated.rs").write_text("must-not-archive\n", encoding="utf-8")
            (tests / "fixture.toml").write_text("case = 'candidate'\n", encoding="utf-8")
    reply = {"protocolVersion": 1, "effectiveModel": "fixture-model", "actualTokens": 3,
             "actualCostUsd": 0, "outcome": "candidate", "scopeObserved": True}
    sys.stdout.write(json.dumps(reply))
    sys.exit(0)
"##;

#[derive(Debug, Clone)]
pub struct CodingFixture {
    pub app: axum::Router,
    pub fake: FakeProbeConfig,
    pub work_id: String,
    pub source_root: PathBuf,
    pub base_commit: String,
}

/// Build a registered-looking Git fixture with representative tracked source and test inputs.
/// The profile gets a real base commit; tests add dirty source WIP after this call.
pub fn seed_workspace(home: &Path) -> (AppConfig, PathBuf, String) {
    seed_workspace_with_repository(home, |_| {})
}

pub fn seed_workspace_with_repository(
    home: &Path,
    adjust_repository: impl FnOnce(&Path),
) -> (AppConfig, PathBuf, String) {
    let mut config = fixture::config(home);
    let root = home.join("repository");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("src/remove.rs"), "pub fn remove_me() {}\n").unwrap();
    fs::write(root.join("src/mode.rs"), "pub fn mode() {}\n").unwrap();
    fs::write(
        root.join("src/target.rs"),
        "pub const TARGET: bool = false;\n",
    )
    .unwrap();
    fs::write(root.join("tests/fixture.toml"), "case = 'base'\n").unwrap();
    git_ok(&root, &["add", "src", "tests"]);
    git_ok(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "coding fixture base",
        ],
    );
    adjust_repository(&root);
    let base = git_stdout(&root, &["rev-parse", "HEAD"]);

    let workspace = &mut config.orchestration.pilot.as_mut().unwrap().workspaces[0];
    workspace.editable_paths = vec![PathBuf::from("src"), PathBuf::from("tests")];
    workspace.required_inputs = vec![PathBuf::from("tests/fixture.toml")];
    workspace.tests = vec![PilotApprovedTest {
        id: "unit".to_owned(),
        argv: vec!["/usr/bin/true".to_owned()],
        cwd: PathBuf::from("."),
        allowed_env_names: Vec::new(),
    }];
    (config, root, base)
}

/// Compose the established probe fake with a real subprocess coder protocol branch.
pub fn write_coding_executable(root: &Path, name: &str) -> PathBuf {
    let code_outputs = if name.contains("fixture-code-output-path") {
        "\"outputs\": [\"workspace:src/main.rs\"],"
    } else {
        "\"outputs\": [\"workspace:src\", \"workspace:tests\"],"
    };
    let source = probes::FAKE_PROBE_SCRIPT
        .replace(
            "probe_class = args[1] if len(args) > 1 else \"missing\"",
            &format!("{CODE_BRANCH}\nprobe_class = args[1] if len(args) > 1 else \"missing\""),
        )
        .replace(
            "\"outputs\": [f\"workspace:{editable}/fix.rs\"],",
            code_outputs,
        );
    let source = if name.contains("fixture-code-input-missing") {
        source.replace(
            "\"inputs\": [f\"workspace:{editable}\"]",
            "\"inputs\": [\"workspace:src/missing.rs\"]",
        )
    } else {
        source
    };
    let path = root.join(name);
    fs::write(&path, source).unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).unwrap();
    path.canonicalize().unwrap()
}

/// Admit one Work and collect all six public planner and Code probe classes.
pub async fn qualified_coding_work(home: &Path, mode: &str) -> CodingFixture {
    qualified_coding_work_full(home, mode, |_| {}).await
}

pub async fn qualified_coding_work_with_repository(
    home: &Path,
    mode: &str,
    adjust_repository: impl FnOnce(&Path),
) -> CodingFixture {
    qualified_coding_work_full(home, mode, adjust_repository).await
}

async fn qualified_coding_work_full(
    home: &Path,
    mode: &str,
    adjust_repository: impl FnOnce(&Path),
) -> CodingFixture {
    let (mut config, source_root, base_commit) =
        seed_workspace_with_repository(home, adjust_repository);
    let executable = write_coding_executable(home, &format!("fixture-{mode}"));
    let fake = probes::fake_probe_config(home, &executable, mode, 5_000);
    probes::setup_fake_profile(&mut config, "fake", fake.clone());
    probes::set_budget_limits(&mut config, 30, 200, 300);
    let app =
        crate::support::build_test_app(home, config.clone(), fixture::credentials(fixture::SECRET))
            .await;
    let envelope = fixture::envelope();
    let work_id = envelope["workId"].as_str().unwrap().to_owned();
    let (status, admitted) =
        fixture::request(app.clone(), "POST", "/api/orchestration/works", envelope).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    planning::qualify(app.clone(), &work_id).await;
    for class in probes::PROBE_CLASSES {
        let (_, _, observed) = probes::submit_work_probe(
            app.clone(),
            &work_id,
            "fake",
            ProbeTask::Code,
            class,
            (class == ProbeClass::Inference).then_some("fixture-model"),
        )
        .await;
        assert_eq!(observed["result"]["code"], "probe_supported", "{observed}");
    }
    CodingFixture {
        app,
        fake,
        work_id,
        source_root,
        base_commit,
    }
}

/// Setup a real subprocess server for crash/restart cases, then qualify Planner and Code.
pub async fn qualified_coding_server(
    home: &Path,
    mode: &str,
) -> (
    probes::ProbeServer,
    AppConfig,
    FakeProbeConfig,
    String,
    PathBuf,
    String,
) {
    qualified_coding_server_with(home, mode, |_| {}).await
}

pub async fn qualified_coding_server_with(
    home: &Path,
    mode: &str,
    adjust: impl FnOnce(&mut AppConfig),
) -> (
    probes::ProbeServer,
    AppConfig,
    FakeProbeConfig,
    String,
    PathBuf,
    String,
) {
    let (mut config, source_root, base_commit) = seed_workspace(home);
    let executable = write_coding_executable(home, &format!("fixture-{mode}"));
    let fake = probes::fake_probe_config(home, &executable, mode, 5_000);
    probes::setup_fake_profile(&mut config, "fake", fake.clone());
    probes::set_budget_limits(&mut config, 30, 200, 300);
    adjust(&mut config);
    let server = probes::ProbeServer::start(home, config.clone(), fixture::SECRET).await;
    let envelope = fixture::envelope();
    let work_id = envelope["workId"].as_str().unwrap().to_owned();
    let (status, admitted) = server
        .request(
            "POST",
            "/api/orchestration/works",
            envelope,
            fixture::SECRET,
        )
        .await;
    assert_eq!(status, 202, "{admitted}");
    qualify_server_task(&server, &work_id, ProbeTask::Planner).await;
    qualify_server_task(&server, &work_id, ProbeTask::Code).await;
    (server, config, fake, work_id, source_root, base_commit)
}

async fn qualify_server_task(server: &probes::ProbeServer, work_id: &str, task: ProbeTask) {
    for class in probes::PROBE_CLASSES {
        let (_, work) = server
            .request(
                "GET",
                &probes::work_path(work_id),
                Value::Null,
                fixture::SECRET,
            )
            .await;
        let (_, report) = server
            .request(
                "GET",
                &probes::connections_path(work_id, task),
                Value::Null,
                fixture::SECRET,
            )
            .await;
        let fingerprint = probes::connection_item(&report, "fake")["contextFingerprint"]
            .as_str()
            .unwrap();
        let command = probes::probe_command(
            Some(work_id),
            work["workVersion"].as_u64().unwrap(),
            fingerprint,
            task,
            class,
            (class == ProbeClass::Inference).then_some("fixture-model"),
        );
        let (status, accepted) = server
            .request(
                "POST",
                &probes::probe_path("fake"),
                command,
                fixture::SECRET,
            )
            .await;
        assert_eq!(status, 202, "{accepted}");
        let invocation_id = accepted["invocationId"].as_str().unwrap().to_owned();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, report) = server
                .request(
                    "GET",
                    &probes::connections_path(work_id, task),
                    Value::Null,
                    fixture::SECRET,
                )
                .await;
            let row = probes::evidence(probes::connection_item(&report, "fake"), &invocation_id);
            if row["state"] == "completed" {
                assert_eq!(row["result"]["code"], "probe_supported", "{row}");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "probe {invocation_id} did not finish: {row}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

pub fn resume_from(work: &Value) -> Value {
    probes::resume_command(
        work["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    )
}

pub async fn wait_for_code_launch(fake: &FakeProbeConfig) -> Value {
    let path = fake.home.join("code-invocations.jsonl");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(contents) = fs::read_to_string(&path) {
            if let Some(line) = contents.lines().last() {
                return serde_json::from_str(line).unwrap();
            }
        }
        assert!(
            Instant::now() < deadline,
            "coder never launched: {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub async fn wait_for_candidate(app: axum::Router, work_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let work = planning::snapshot(app.clone(), work_id).await;
        if work["coding"]["candidates"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            return work;
        }
        assert!(
            Instant::now() < deadline,
            "coding did not register a candidate: {work}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn wait_for_marker(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(value) = fs::read_to_string(path) {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "fixture marker absent: {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Capture the source checkout's real files plus Git's staged and unstaged state.
/// The exact index bytes catch accidental add/reset/stash operations as well.
#[derive(Debug, PartialEq, Eq)]
pub struct SourceSnapshot {
    pub files: BTreeMap<PathBuf, FileImage>,
    pub index: Vec<u8>,
    pub status: Vec<u8>,
    pub staged_diff: Vec<u8>,
    pub unstaged_diff: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileImage {
    Regular { bytes: Vec<u8>, mode: u32 },
    Symlink { target: PathBuf },
}

pub fn source_snapshot(root: &Path) -> SourceSnapshot {
    let mut files = BTreeMap::new();
    capture_files(root, root, &mut files);
    let index_path = PathBuf::from(git_stdout(root, &["rev-parse", "--git-path", "index"]));
    let index_path = if index_path.is_absolute() {
        index_path
    } else {
        root.join(index_path)
    };
    SourceSnapshot {
        files,
        index: fs::read(index_path).unwrap(),
        status: git_output(root, &["status", "--porcelain=v2", "--untracked=all"]).stdout,
        staged_diff: git_output(root, &["diff", "--cached", "--binary"]).stdout,
        unstaged_diff: git_output(root, &["diff", "--binary"]).stdout,
    }
}

fn capture_files(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, FileImage>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let name = entry.file_name();
        if path == root.join(".git") || name == ".git" {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).unwrap();
        let relative = path.strip_prefix(root).unwrap().to_path_buf();
        if metadata.file_type().is_symlink() {
            out.insert(
                relative,
                FileImage::Symlink {
                    target: fs::read_link(&path).unwrap(),
                },
            );
        } else if metadata.is_dir() {
            capture_files(root, &path, out);
        } else if metadata.is_file() {
            out.insert(
                relative,
                FileImage::Regular {
                    bytes: fs::read(&path).unwrap(),
                    mode: metadata.permissions().mode() & 0o777,
                },
            );
        }
    }
}

fn git_output(root: &Path, args: &[&str]) -> Output {
    let output = Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root.parent().unwrap_or(root))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn git_stdout(root: &Path, args: &[&str]) -> String {
    String::from_utf8(git_output(root, args).stdout)
        .unwrap()
        .trim()
        .to_owned()
}

pub fn git_ok(root: &Path, args: &[&str]) {
    git_output(root, args);
}

/// Make distinct staged, unstaged, and untracked source WIP after the pinned base.
pub fn make_dirty_source(root: &Path) {
    fs::write(
        root.join("src/main.rs"),
        "fn main() { println!(\"staged\"); }\n",
    )
    .unwrap();
    git_ok(root, &["add", "src/main.rs"]);
    fs::write(
        root.join("src/main.rs"),
        "fn main() { println!(\"working tree\"); }\n",
    )
    .unwrap();
    fs::write(root.join("src/untracked.rs"), "pub fn user_wip() {}\n").unwrap();
    fs::write(root.join("scratch-staged.txt"), "staged untracked WIP\n").unwrap();
    git_ok(root, &["add", "scratch-staged.txt"]);
}

/// Resolve one regular candidate file's declared byte encoding for strong public assertions.
pub fn assert_file_bytes(file: &Value, relative: &str, bytes: &[u8]) {
    assert_eq!(file["path"], relative, "{file}");
    assert_eq!(file["contentHex"], hex::encode(bytes), "{file}");
}

pub fn launch_count(fake: &FakeProbeConfig, protocol: &str) -> usize {
    fs::read_to_string(fake.home.join("launches"))
        .map(|launches| launches.lines().filter(|line| *line == protocol).count())
        .unwrap_or(0)
}

pub fn code_launch_count(fake: &FakeProbeConfig) -> usize {
    launch_count(fake, "--rushdino-code-v1")
}

/// Advance the selected branch without checking out or changing index/worktree bytes.
pub fn advance_selected_ref(root: &Path, base_commit: &str) -> String {
    let tree_arg = format!("{base_commit}^{{tree}}");
    let tree = git_stdout(root, &["rev-parse", &tree_arg]);
    let moved = git_stdout(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit-tree",
            &tree,
            "-p",
            base_commit,
            "-m",
            "moved selected ref after admission",
        ],
    );
    git_ok(root, &["update-ref", "refs/heads/dev", &moved, base_commit]);
    moved
}

/// Find the real immutable candidate manifest file by its public opaque ID.
pub fn stored_candidate_manifest(root: &Path, candidate_id: &str) -> (PathBuf, Vec<u8>) {
    let candidate_root = root.join("pilot-candidates");
    for entry in walkdir::WalkDir::new(&candidate_root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
    {
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if manifest["candidateId"] == candidate_id {
            return (entry.path().to_path_buf(), bytes);
        }
    }
    panic!(
        "candidate manifest {candidate_id} is absent from {}",
        candidate_root.display()
    );
}
