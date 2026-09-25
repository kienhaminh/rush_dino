#[path = "support/pilot_coding.rs"]
mod coding;
#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_planning.rs"]
mod planning;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use axum::http::StatusCode;
use coding::*;
use fixture::request;
use planning::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

#[tokio::test]
async fn candidate_is_pinned_immutable_and_source_wip_stays_byte_identical() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let fixture = qualified_coding_work(home.path(), "fixture-code-candidate").await;
    make_dirty_source(&fixture.source_root);
    let source_before = source_snapshot(&fixture.source_root);

    let before = snapshot(fixture.app.clone(), &fixture.work_id).await;
    assert_eq!(before["baseCommit"], fixture.base_commit);
    let moved_ref = advance_selected_ref(&fixture.source_root, &fixture.base_commit);
    assert_ne!(moved_ref, fixture.base_commit);
    assert_eq!(source_snapshot(&fixture.source_root), source_before);
    let (status, accepted) =
        resume(fixture.app.clone(), &fixture.work_id, resume_from(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let child = wait_for_code_launch(&fixture.fake).await;
    let candidate_root = Path::new(child["workspaceRoot"].as_str().unwrap());
    assert_ne!(
        candidate_root, fixture.source_root,
        "coder must use an isolated worktree"
    );
    assert!(!candidate_root.join("src/untracked.rs").exists());
    assert!(!candidate_root.join("scratch-staged.txt").exists());
    assert_eq!(child["baseCommit"], fixture.base_commit);
    assert_eq!(
        git_head(candidate_root),
        fixture.base_commit,
        "worktree starts at pinned base"
    );
    assert_eq!(child["workId"], fixture.work_id);
    assert!(child["revisionId"].is_string() && child["runId"].is_string());

    let work = wait_for_candidate(fixture.app.clone(), &fixture.work_id).await;
    assert_ne!(
        work["state"], "completed",
        "a coder result cannot accept Work"
    );
    let candidates = work["coding"]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1, "{work}");
    assert_eq!(candidates[0]["verified"], false);
    let artifact_id = candidates[0]["artifactId"].as_str().unwrap();
    let digest = candidates[0]["digest"].as_str().unwrap();
    assert_eq!(digest.len(), 64);
    assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let path = format!(
        "{}/artifacts/{artifact_id}",
        probes::work_path(&fixture.work_id)
    );
    let (status, manifest) = request(fixture.app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{manifest}");
    assert_eq!(manifest["digest"], candidates[0]["digest"]);
    assert_eq!(manifest["baseCommit"], fixture.base_commit);
    assert_eq!(manifest["context"]["workId"], fixture.work_id);
    assert_eq!(manifest["context"]["revisionId"], work["revisionId"]);
    assert_eq!(manifest["context"]["runId"], work["runId"]);
    assert_eq!(
        manifest["context"]["attemptId"],
        work["coding"]["attempts"][0]["attemptId"]
    );
    assert_eq!(
        manifest["context"]["nodeId"],
        work["coding"]["attempts"][0]["nodeId"]
    );
    assert_eq!(manifest["context"]["processesStopped"], true);
    assert_eq!(
        manifest["declaredInputs"],
        json!(["src", "tests/fixture.toml"])
    );
    let fingerprints = manifest["declaredInputFingerprints"]
        .as_array()
        .unwrap_or_else(|| panic!("candidate omitted declared input fingerprints: {manifest}"));
    let fingerprint = |path: &str| {
        fingerprints
            .iter()
            .find(|item| item["path"] == path)
            .unwrap_or_else(|| panic!("candidate omitted fingerprint for {path}: {manifest}"))
    };
    let src_fingerprint = fingerprint("src");
    assert_eq!(src_fingerprint["kind"], "directory");
    assert_eq!(src_fingerprint["entryCount"], 5);
    assert_eq!(
        src_fingerprint["sizeBytes"],
        json!([
            b"fn main() { println!(\"candidate\"); }\n".len(),
            b"pub fn executable() {}\n".len(),
            b"pub fn added() {}\n".len(),
            b"target.rs".len(),
            b"pub const TARGET: bool = true;\n".len(),
        ]
        .iter()
        .sum::<usize>() as u64)
    );
    assert_eq!(src_fingerprint["sha256"].as_str().unwrap().len(), 64);
    let test_config_fingerprint = fingerprint("tests/fixture.toml");
    assert_eq!(test_config_fingerprint["kind"], "regular_file");
    assert_eq!(
        test_config_fingerprint["sizeBytes"],
        b"case = 'candidate'\n".len() as u64
    );
    assert_eq!(
        test_config_fingerprint["sha256"],
        manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == "tests/fixture.toml")
            .unwrap()["sha256"]
    );
    assert!(!manifest["inclusionPolicy"]
        .as_str()
        .unwrap_or_default()
        .is_empty());
    assert!(!manifest["exclusionPolicy"]
        .as_str()
        .unwrap_or_default()
        .is_empty());

    let files = manifest["files"].as_array().unwrap();
    assert!(!files.iter().any(|file| {
        file["path"] == "src/untracked.rs" || file["path"] == "scratch-staged.txt"
    }));
    let file = |path: &str| {
        files
            .iter()
            .find(|file| file["path"] == path)
            .unwrap_or_else(|| panic!("candidate is missing {path}: {manifest}"))
    };
    assert_eq!(file("src/main.rs")["change"], "modified");
    assert_file_bytes(
        file("src/main.rs"),
        "src/main.rs",
        b"fn main() { println!(\"candidate\"); }\n",
    );
    assert_eq!(file("src/remove.rs")["change"], "deleted");
    assert_eq!(file("src/new.rs")["change"], "added");
    assert_file_bytes(file("src/new.rs"), "src/new.rs", b"pub fn added() {}\n");
    assert!(file("src/mode.rs")["mode"].as_u64().unwrap() & 0o111 != 0);
    assert_eq!(file("src/safe-link.rs")["kind"], "symlink");
    assert_eq!(file("src/safe-link.rs")["symlinkTarget"], "target.rs");
    assert_eq!(file("tests/fixture.toml")["change"], "modified");
    assert_file_bytes(
        file("tests/fixture.toml"),
        "tests/fixture.toml",
        b"case = 'candidate'\n",
    );

    let excluded = manifest["excludedPaths"].as_array().unwrap();
    assert!(
        excluded
            .iter()
            .any(|item| { item["path"] == "src/.env" && item["reason"] == "secret_file" }),
        "secret exclusion must be explicit: {manifest}"
    );
    assert!(
        excluded
            .iter()
            .any(|item| { item["path"] == "src/target" && item["reason"] == "build_cache" }),
        "build-cache exclusion must be explicit: {manifest}"
    );
    assert!(!files.iter().any(|file| {
        file["path"] == "src/.env"
            || file["path"]
                .as_str()
                .is_some_and(|path| path.starts_with("src/target/"))
    }));
    let diff_bytes = hex::decode(manifest["diffHex"].as_str().unwrap()).unwrap();
    let diff = String::from_utf8_lossy(&diff_bytes);
    assert!(
        !diff.contains("src/.env"),
        "secret entered candidate diff: {diff}"
    );
    assert!(
        !diff.contains("src/target/"),
        "build cache entered candidate diff: {diff}"
    );

    // Registry metadata alone cannot make a missing or corrupt immutable payload readable.
    let (stored_path, stored_bytes) = stored_candidate_manifest(home.path(), artifact_id);
    let backup = home.path().join("candidate-manifest.saved");
    fs::rename(&stored_path, &backup).unwrap();
    let (status, missing) = request(fixture.app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{missing}");
    assert_eq!(missing["error"], "candidate_missing");
    fs::rename(&backup, &stored_path).unwrap();

    fs::write(&stored_path, b"{corrupt manifest").unwrap();
    let (status, corrupt) = request(fixture.app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "{corrupt}");
    assert_eq!(corrupt["error"], "candidate_corrupt");
    fs::write(&stored_path, &stored_bytes).unwrap();
    let (status, restored) = request(fixture.app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored, manifest);

    // Mutating the retained worktree after freeze cannot mutate the public archive.
    let live_candidate_root = Path::new(
        work["coding"]["workspace"]["path"]
            .as_str()
            .expect("coding workspace path is exposed in the public snapshot"),
    );
    assert_ne!(live_candidate_root, fixture.source_root);
    fs::write(
        live_candidate_root.join("src/main.rs"),
        b"post-freeze live worktree mutation\n",
    )
    .unwrap();
    fs::write(
        live_candidate_root.join("src/after-freeze.rs"),
        b"must not enter archived candidate\n",
    )
    .unwrap();
    let (status, still_frozen) = request(fixture.app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{still_frozen}");
    assert_eq!(still_frozen, manifest);

    let other = fixture::envelope();
    let other_id = other["workId"].as_str().unwrap().to_owned();
    let (status, body) = request(
        fixture.app.clone(),
        "POST",
        "/api/orchestration/works",
        other,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    for (work_id, candidate_id) in [
        (other_id.as_str(), artifact_id),
        (fixture.work_id.as_str(), "missing-candidate"),
        (fixture.work_id.as_str(), "%2e%2e%2f..%2fetc%2fpasswd"),
    ] {
        let path = format!("{}/artifacts/{candidate_id}", probes::work_path(work_id));
        let (status, response) = request(fixture.app.clone(), "GET", &path, Value::Null).await;
        assert_ne!(
            status,
            StatusCode::OK,
            "unexpectedly read {candidate_id}: {response}"
        );
    }

    let event_log = events(fixture.app.clone(), &fixture.work_id).await;
    let registered = event_log
        .iter()
        .find(|event| event["type"] == "candidate_recorded")
        .unwrap();
    assert_eq!(registered["payload"]["completed"], false);
    assert_eq!(registered["payload"]["verified"], false);
    assert_eq!(source_snapshot(&fixture.source_root), source_before);
    assert_eq!(code_launch_count(&fixture.fake), 1);
}

#[tokio::test]
async fn out_of_scope_coder_changes_fail_closed_without_registering_a_candidate() {
    let _serial = serial().await;
    for mode in ["fixture-code-scope-path", "fixture-code-symlink-escape"] {
        let home = tempfile::tempdir().unwrap();
        let fixture = qualified_coding_work(home.path(), mode).await;
        let source_before = source_snapshot(&fixture.source_root);
        let before = snapshot(fixture.app.clone(), &fixture.work_id).await;
        let (status, accepted) =
            resume(fixture.app.clone(), &fixture.work_id, resume_from(&before)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");

        let work = wait_for_coding_settled(fixture.app.clone(), &fixture.work_id).await;
        assert_ne!(
            work["state"], "completed",
            "scope violation cannot complete Work"
        );
        assert!(
            work["coding"]["candidates"].as_array().unwrap().is_empty(),
            "{work}"
        );
        let attempt = &work["coding"]["attempts"][0];
        assert_eq!(attempt["state"], "failed", "{attempt}");
        let outcome = attempt["outcomeCode"].as_str().unwrap_or_default();
        assert!(
            outcome.contains("scope")
                || outcome.contains("editable")
                || outcome.contains("symlink"),
            "{attempt}"
        );
        assert_eq!(source_snapshot(&fixture.source_root), source_before);
    }
}

#[tokio::test]
async fn coder_changes_outside_planner_outputs_fail_without_registering_a_candidate() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let fixture = qualified_coding_work(home.path(), "fixture-code-output-path").await;
    make_dirty_source(&fixture.source_root);
    let source_before = source_snapshot(&fixture.source_root);
    let before = snapshot(fixture.app.clone(), &fixture.work_id).await;
    let (status, accepted) =
        resume(fixture.app.clone(), &fixture.work_id, resume_from(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");

    let child = wait_for_code_launch(&fixture.fake).await;
    let workspace = Path::new(child["workspaceRoot"].as_str().unwrap());
    // The launch record precedes file writes; inspect only after the child settles.
    let work = wait_for_coding_settled(fixture.app.clone(), &fixture.work_id).await;
    assert_eq!(
        fs::read(workspace.join("src/main.rs")).unwrap(),
        b"fn main() { println!(\"candidate\"); }\n"
    );
    assert!(!workspace.join("src/remove.rs").exists());
    assert_eq!(
        fs::read(workspace.join("tests/fixture.toml")).unwrap(),
        b"case = 'candidate'\n"
    );

    assert_ne!(
        work["state"], "completed",
        "undeclared outputs cannot complete Work"
    );
    assert!(
        work["coding"]["candidates"].as_array().unwrap().is_empty(),
        "{work}"
    );
    let attempt = &work["coding"]["attempts"][0];
    assert_eq!(attempt["state"], "failed", "{attempt}");
    assert_eq!(
        attempt["outcomeCode"], "undeclared_output_violation",
        "{attempt}"
    );
    assert_eq!(source_snapshot(&fixture.source_root), source_before);
}

#[tokio::test]
async fn missing_declared_input_blocks_before_coder_spawn() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let fixture = qualified_coding_work(home.path(), "fixture-code-input-missing").await;
    let before = snapshot(fixture.app.clone(), &fixture.work_id).await;
    let (status, accepted) =
        resume(fixture.app.clone(), &fixture.work_id, resume_from(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let work = wait_for_coding_settled(fixture.app.clone(), &fixture.work_id).await;
    assert_eq!(
        work["coding"]["attempts"][0]["outcomeCode"],
        "workspace_input_missing"
    );
    assert!(work["coding"]["candidates"].as_array().unwrap().is_empty());
    assert_eq!(code_launch_count(&fixture.fake), 0);
}

#[tokio::test]
async fn unresolved_lfs_and_git_submodule_inputs_block_coder_launch() {
    let _serial = serial().await;
    for (mode, prepare, expected) in [
        (
            "fixture-code-candidate",
            add_lfs_pointer as fn(&Path),
            "lfs_pointer_unresolved",
        ),
        (
            "fixture-code-candidate",
            add_git_submodule as fn(&Path),
            "submodule_unsupported",
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let fixture = qualified_coding_work_with_repository(home.path(), mode, prepare).await;
        let source_before = source_snapshot(&fixture.source_root);
        let before = snapshot(fixture.app.clone(), &fixture.work_id).await;
        let (status, accepted) =
            resume(fixture.app.clone(), &fixture.work_id, resume_from(&before)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let work = wait_for_workspace_block(fixture.app.clone(), &fixture.work_id, expected).await;
        assert_ne!(
            work["state"], "completed",
            "unsupported input cannot satisfy Work"
        );
        assert!(
            work["coding"]["candidates"].as_array().unwrap().is_empty(),
            "{work}"
        );
        assert_eq!(
            code_launch_count(&fixture.fake),
            0,
            "block before subprocess launch"
        );
        assert_eq!(source_snapshot(&fixture.source_root), source_before);
    }
}

#[tokio::test]
async fn cancellation_stops_the_coder_process_group_before_reporting_cancelled() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let fixture = qualified_coding_work(home.path(), "fixture-code-hold-tree").await;
    make_dirty_source(&fixture.source_root);
    let source_before = source_snapshot(&fixture.source_root);
    let before = snapshot(fixture.app.clone(), &fixture.work_id).await;
    let (status, accepted) =
        resume(fixture.app.clone(), &fixture.work_id, resume_from(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");

    let worker = wait_for_marker(&fixture.fake.home.join("code-started"))
        .await
        .trim()
        .parse::<i32>()
        .unwrap();
    let descendant = wait_for_marker(&fixture.fake.home.join("code-descendant.pid"))
        .await
        .trim()
        .parse::<i32>()
        .unwrap();
    let _cleanup = ProcessGroupGuard(worker);
    assert!(planning::alive(worker) && planning::alive(descendant));
    let (status, cancel) = request(
        fixture.app.clone(),
        "POST",
        &format!("{}/commands", probes::work_path(&fixture.work_id)),
        cancel_body(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{cancel}");
    let work = wait_for_work(fixture.app.clone(), &fixture.work_id, |w| {
        w["state"] != "cancelling"
    })
    .await;
    assert_eq!(work["state"], "cancelled", "{work}");
    assert!(wait_gone(worker).await, "coder process is reaped");
    assert!(wait_gone(descendant).await, "coder descendant is stopped");
    assert!(work["coding"]["candidates"].as_array().unwrap().is_empty());
    assert_eq!(
        work["coding"]["attempts"][0]["outcomeCode"],
        "work_cancelled"
    );
    assert_eq!(source_snapshot(&fixture.source_root), source_before);
}

#[tokio::test]
async fn restart_after_coder_intent_stays_unknown_and_never_relaunches() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let (server, config, fake, work_id, source_root, _) =
        qualified_coding_server(home.path(), "fixture-code-hold").await;
    make_dirty_source(&source_root);
    let source_before = source_snapshot(&source_root);
    let (_, before) = server
        .request(
            "GET",
            &probes::work_path(&work_id),
            Value::Null,
            fixture::SECRET,
        )
        .await;
    let (status, accepted) = server
        .request(
            "POST",
            &format!("{}/commands", probes::work_path(&work_id)),
            resume_from(&before),
            fixture::SECRET,
        )
        .await;
    assert_eq!(status, 202, "{accepted}");
    let pid = wait_for_marker(&fake.home.join("code-started"))
        .await
        .trim()
        .parse::<i32>()
        .unwrap();
    let _cleanup = ProcessGroupGuard(pid);
    assert_eq!(code_launch_count(&fake), 1);
    drop(server);

    let restarted = probes::ProbeServer::start(home.path(), config, fixture::SECRET).await;
    let work = wait_state(&restarted, &work_id, |w| w["state"] == "unknown").await;
    assert_eq!(work["reason"], "invocation_unresolved", "{work}");
    assert!(work["coding"]["candidates"].as_array().unwrap().is_empty());
    assert_eq!(work["coding"]["attempts"][0]["state"], "unknown");
    assert_eq!(work["budget"]["tokensUnknown"], true);
    let (status, blocked) = restarted
        .request(
            "POST",
            &format!("{}/commands", probes::work_path(&work_id)),
            resume_from(&work),
            fixture::SECRET,
        )
        .await;
    assert_eq!(status, 409, "{blocked}");
    assert_eq!(
        code_launch_count(&fake),
        1,
        "unknown intent cannot be redispatched"
    );
    assert_eq!(source_snapshot(&source_root), source_before);
}

#[tokio::test]
async fn orphaned_candidate_archive_registers_once_and_reads_identically_after_restart() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let barriers = home.path().join("barriers");
    fs::create_dir_all(&barriers).unwrap();
    let before_registration = barriers.join("candidate-before-registration.hold");
    fs::write(&before_registration, b"hold").unwrap();
    fs::write(barriers.join("crash-after-candidate-archive"), b"crash").unwrap();
    let configured_barriers = barriers.clone();
    let (mut server, config, fake, work_id, source_root, base_commit) =
        qualified_coding_server_with(home.path(), "fixture-code-candidate", move |config| {
            config
                .orchestration
                .pilot
                .as_mut()
                .unwrap()
                .test_barrier_dir = Some(configured_barriers);
        })
        .await;
    make_dirty_source(&source_root);
    let source_before = source_snapshot(&source_root);
    let (_, before) = server
        .request(
            "GET",
            &probes::work_path(&work_id),
            Value::Null,
            fixture::SECRET,
        )
        .await;
    let (status, accepted) = server
        .request(
            "POST",
            &format!("{}/commands", probes::work_path(&work_id)),
            resume_from(&before),
            fixture::SECRET,
        )
        .await;
    assert_eq!(status, 202, "{accepted}");
    wait_for_marker(&fake.home.join("code-invocations.jsonl")).await;
    planning::wait_for_file(&barriers.join("candidate-before-registration.reached")).await;
    let held = server
        .request(
            "GET",
            &probes::work_path(&work_id),
            Value::Null,
            fixture::SECRET,
        )
        .await
        .1;
    assert!(held["coding"]["candidates"].as_array().unwrap().is_empty());
    fs::remove_file(before_registration).unwrap();
    wait_server_exit(&mut server).await;
    drop(server);
    assert_eq!(code_launch_count(&fake), 1);

    let barrier_file = home.path().join("barriers/crash-after-candidate-archive");
    fs::remove_file(barrier_file).unwrap();
    let restarted = probes::ProbeServer::start(home.path(), config.clone(), fixture::SECRET).await;
    let work = wait_for_candidate_server(&restarted, &work_id).await;
    assert_ne!(
        work["state"], "completed",
        "orphan registration is not acceptance"
    );
    assert_eq!(work["coding"]["candidates"].as_array().unwrap().len(), 1);
    let artifact = work["coding"]["candidates"][0]["artifactId"]
        .as_str()
        .unwrap();
    let path = format!("{}/artifacts/{artifact}", probes::work_path(&work_id));
    let (status, first) = restarted
        .request("GET", &path, Value::Null, fixture::SECRET)
        .await;
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["baseCommit"], base_commit);
    assert_eq!(first["digest"], work["coding"]["candidates"][0]["digest"]);
    assert_eq!(source_snapshot(&source_root), source_before);
    drop(restarted);

    let again = probes::ProbeServer::start(home.path(), config, fixture::SECRET).await;
    let (status, second) = again
        .request("GET", &path, Value::Null, fixture::SECRET)
        .await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(
        second, first,
        "candidate manifest bytes remain stable after restart"
    );
    assert_eq!(
        code_launch_count(&fake),
        1,
        "registered candidate is never regenerated"
    );
}

async fn wait_for_coding_settled(app: axum::Router, work_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let work = snapshot(app.clone(), work_id).await;
        if work["coding"]["attempts"]
            .as_array()
            .is_some_and(|attempts| attempts.iter().any(|a| a["state"] == "failed"))
        {
            return work;
        }
        assert!(
            Instant::now() < deadline,
            "coder failure did not settle: {work}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_for_workspace_block(app: axum::Router, work_id: &str, reason: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let work = snapshot(app.clone(), work_id).await;
        if work["state"] == "waiting_for_input" && work["reason"] == reason {
            return work;
        }
        assert!(
            Instant::now() < deadline,
            "workspace was not blocked for {reason}: {work}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_state(
    server: &probes::ProbeServer,
    work_id: &str,
    done: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (status, work) = server
            .request(
                "GET",
                &probes::work_path(work_id),
                Value::Null,
                fixture::SECRET,
            )
            .await;
        assert_eq!(status, 200, "{work}");
        if done(&work) {
            return work;
        }
        assert!(
            Instant::now() < deadline,
            "Work did not reach expected state: {work}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_for_candidate_server(server: &probes::ProbeServer, work_id: &str) -> Value {
    wait_state(server, work_id, |work| {
        work["coding"]["candidates"]
            .as_array()
            .is_some_and(|candidates| !candidates.is_empty())
    })
    .await
}

async fn wait_server_exit(server: &mut probes::ProbeServer) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if server.try_wait().unwrap().is_some() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "server did not crash at candidate archive failpoint"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn git_head(path: &Path) -> String {
    let output = std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .current_dir(path)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn add_lfs_pointer(root: &Path) {
    fs::write(
        root.join("src/model.bin"),
        b"version https://git-lfs.github.com/spec/v1\noid sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nsize 12\n",
    )
    .unwrap();
    let output = std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .current_dir(root)
        .args(["add", "src/model.bin"])
        .status()
        .unwrap();
    assert!(output.success());
    git_ok(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "unresolved LFS fixture",
        ],
    );
}

fn add_git_submodule(root: &Path) {
    let submodule = root.parent().unwrap().join("submodule-source");
    fs::create_dir_all(&submodule).unwrap();
    let output = std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .current_dir(&submodule)
        .args(["init", "--quiet", "-b", "dev"])
        .status()
        .unwrap();
    assert!(output.success());
    fs::write(submodule.join("lib.rs"), "pub fn fixture() {}\n").unwrap();
    git_ok(&submodule, &["add", "lib.rs"]);
    git_ok(
        &submodule,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "submodule fixture",
        ],
    );
    let output = std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .current_dir(root)
        .args([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            submodule.to_str().unwrap(),
            "vendor/fixture",
        ])
        .status()
        .unwrap();
    assert!(output.success());
    git_ok(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "submodule pointer fixture",
        ],
    );
}

struct ProcessGroupGuard(i32);

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        unsafe {
            libc::kill(-self.0, libc::SIGKILL);
        }
    }
}
