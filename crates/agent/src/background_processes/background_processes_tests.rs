use std::{path::Path, time::Duration};

use super::*;
use crate::background_process_output::{
    OUTPUT_MAX_BYTES, OUTPUT_MAX_LINES, PAGE_MAX_BYTES, PAGE_MAX_LINES,
};

fn launch(command: &str, cwd: &Path) -> Launch {
    Launch {
        command: command.to_owned(),
        cwd: cwd.to_path_buf(),
        env: Vec::new(),
        name: None,
        lifetime: None,
        idle_timeout: None,
        owner: None,
        tracer: None,
        guard: None,
    }
}

fn agent(actor: &str, conversation: &str) -> Caller {
    Caller {
        actor: actor.to_owned(),
        conversation: Some(conversation.to_owned()),
        ..Caller::default()
    }
}

/// Whether `pid` runs; a zombie waiting for a parent that never reaps it does not.
fn alive(pid: i32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let state = stat.rsplit(')').next().unwrap_or_default().trim_start();
        return !state.starts_with('Z');
    }
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

async fn gone(pid: i32) -> bool {
    for _ in 0..50 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

fn wait_for(pattern: &str, secs: u64) -> WaitQuery {
    WaitQuery {
        for_output: Some(pattern.to_owned()),
        since: None,
        timeout_secs: Some(secs),
    }
}

#[tokio::test]
async fn a_process_starts_logs_matches_a_ready_line_and_stops() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let mut start = launch(
        "echo booting; echo warn >&2; printf 'ready on 4000\\n'; exec sleep 30",
        home.path(),
    );
    start.name = Some("dev".into());
    start.env = vec![("GREETING".into(), "hi".into())];
    let started = registry.start(start).unwrap();
    assert_eq!(started.state, State::Running);
    assert!(started.id.starts_with("proc_"));

    let ready = registry
        .wait(None, "dev", wait_for("ready on \\d+", 10))
        .await
        .unwrap();
    assert_eq!(ready.outcome, WaitResult::Matched);
    assert_eq!(ready.line.unwrap().text, "ready on 4000");
    // stderr has its own pipe and reader, so its line can land after a later stdout one.
    let warned = registry
        .wait(None, "dev", wait_for("^warn$", 10))
        .await
        .unwrap();
    assert_eq!(warned.outcome, WaitResult::Matched);

    let page = registry
        .logs(None, &started.id, LogQuery::default())
        .await
        .unwrap();
    let texts: Vec<&str> = page.page.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(
        texts.contains(&"booting") && texts.contains(&"warn"),
        "{texts:?}"
    );
    let warn = page.page.lines.iter().find(|l| l.text == "warn").unwrap();
    assert_eq!(warn.stream, Stream::Stderr);
    let only_err = registry
        .logs(
            None,
            "dev",
            LogQuery {
                stream: Some(Stream::Stderr),
                ..LogQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(only_err.page.lines.len(), 1);
    let grep = registry
        .logs(
            None,
            "dev",
            LogQuery {
                grep: Some("^boot".into()),
                ..LogQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(grep.page.lines.len(), 1);
    let after = registry
        .logs(
            None,
            "dev",
            LogQuery {
                since: Some(page.page.next),
                ..LogQuery::default()
            },
        )
        .await
        .unwrap();
    assert!(after.page.lines.is_empty());

    let pid = started.pid.unwrap() as i32;
    let stopped = registry.stop(None, "dev").await.unwrap();
    assert_eq!(stopped.state, State::Killed);
    assert_eq!(stopped.stop_reason.as_deref(), Some(reason::STOPPED));
    assert!(stopped.ended_at.is_some());
    assert!(gone(pid).await);
    assert!(!home.path().join("bg").join(RECORDS).exists());
}

#[tokio::test]
async fn an_exit_code_is_kept_and_a_wait_for_output_reports_the_exit() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let started = registry
        .start(launch(
            "echo compiling; echo 'error: boom' >&2; exit 3",
            home.path(),
        ))
        .unwrap();
    let outcome = registry
        .wait(None, &started.id, wait_for("listening", 10))
        .await
        .unwrap();
    assert_eq!(outcome.outcome, WaitResult::Exited);
    assert_eq!(outcome.process.state, State::Exited);
    assert_eq!(outcome.process.exit_code, Some(3));
    assert!(outcome.tail.iter().any(|line| line.text == "error: boom"));

    let ended = registry
        .wait(
            None,
            &started.id,
            WaitQuery {
                timeout_secs: Some(5),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(ended.outcome, WaitResult::Exited);
}

#[tokio::test]
async fn a_wait_times_out_and_a_partial_line_still_matches() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let started = registry
        .start(launch("printf 'prompt> '; exec sleep 30", home.path()))
        .unwrap();
    let timed_out = registry
        .wait(None, &started.id, wait_for("never", 1))
        .await
        .unwrap();
    assert_eq!(timed_out.outcome, WaitResult::TimedOut);
    let partial = registry
        .wait(None, &started.id, wait_for("prompt>", 5))
        .await
        .unwrap();
    assert_eq!(partial.outcome, WaitResult::Matched);
    assert!(registry
        .wait(None, &started.id, wait_for("(", 1))
        .await
        .is_err());
    registry.shutdown().await;
    assert_eq!(
        registry
            .get(None, &started.id)
            .unwrap()
            .stop_reason
            .as_deref(),
        Some(reason::SHUTDOWN)
    );
}

#[tokio::test]
async fn a_followed_read_returns_what_arrives_in_its_window() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let started = registry
        .start(launch(
            "echo first; sleep 0.5; echo second; exec sleep 30",
            home.path(),
        ))
        .unwrap();
    registry
        .wait(None, &started.id, wait_for("first", 5))
        .await
        .unwrap();
    let page = registry
        .logs(
            None,
            &started.id,
            LogQuery {
                follow_for_secs: Some(2),
                ..LogQuery::default()
            },
        )
        .await
        .unwrap();
    let texts: Vec<&str> = page.page.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["second"]);
    registry.shutdown().await;
}

#[tokio::test]
async fn stopping_kills_the_whole_process_group_including_children() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    // The shell ignores SIGTERM and its child prints its pid, so the stop must escalate to the
    // group's SIGKILL and take the child with it.
    let started = registry
        .start(launch(
            "trap '' TERM; sleep 60 & echo child $!; wait",
            home.path(),
        ))
        .unwrap();
    let line = registry
        .wait(None, &started.id, wait_for("^child \\d+", 5))
        .await
        .unwrap()
        .line
        .unwrap();
    let child: i32 = line.text.trim_start_matches("child ").parse().unwrap();
    assert!(alive(child));
    let stopped = registry.stop(None, &started.id).await.unwrap();
    assert_eq!(stopped.state, State::Killed);
    assert!(gone(child).await, "the child outlived the stop");
    assert!(gone(started.pid.unwrap() as i32).await);
}

#[tokio::test]
async fn a_process_that_exits_takes_its_leftover_children_with_it() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let started = registry
        .start(launch("sleep 60 & echo child $!", home.path()))
        .unwrap();
    let outcome = registry
        .wait(
            None,
            &started.id,
            WaitQuery {
                timeout_secs: Some(10),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome.process.exit_code, Some(0));
    let line = registry
        .logs(None, &started.id, LogQuery::default())
        .await
        .unwrap()
        .page
        .lines
        .remove(0);
    let child: i32 = line.text.trim_start_matches("child ").parse().unwrap();
    assert!(gone(child).await);
}

#[tokio::test]
async fn the_lifetime_stops_a_process() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let mut start = launch("exec sleep 30", home.path());
    start.lifetime = Some(Duration::from_secs(1));
    let started = registry.start(start).unwrap();
    let outcome = registry
        .wait(
            None,
            &started.id,
            WaitQuery {
                timeout_secs: Some(10),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome.process.state, State::Killed);
    assert_eq!(
        outcome.process.stop_reason.as_deref(),
        Some(reason::LIFETIME)
    );

    let mut bad = launch("true", home.path());
    bad.lifetime = Some(MAX_LIFETIME + Duration::from_secs(1));
    assert!(registry.start(bad).is_err());
}

#[tokio::test]
async fn agents_see_only_their_own_processes_and_the_operator_sees_all() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let start_as = |caller: Option<Caller>, name: &str| {
        let mut start = launch("exec sleep 30", home.path());
        start.owner = caller;
        start.name = Some(name.to_owned());
        registry.start(start).unwrap().id
    };
    let main = agent("main", "desktop");
    let bronto = agent("bronto", "inbox-bronto");
    let ankylo = agent("ankylo", "inbox-ankylo");
    let other = agent("raptor", "inbox-raptor");
    let main_id = start_as(Some(main.clone()), "web");
    let bronto_id = start_as(Some(bronto.clone()), "api");
    start_as(Some(other.clone()), "db");
    start_as(None, "operator");

    let names = |caller: Option<&Caller>| -> Vec<String> {
        let mut names: Vec<String> = registry
            .list(caller)
            .into_iter()
            .filter_map(|p| p.name)
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(None), ["api", "db", "operator", "web"]);
    assert_eq!(names(Some(&main)), ["web"]);
    assert_eq!(names(Some(&bronto)), ["api"]);
    assert!(names(Some(&ankylo)).is_empty());
    assert_eq!(names(Some(&other)), ["db"]);

    assert!(registry.get(Some(&main), &bronto_id).is_err());
    assert!(registry.stop(Some(&other), "api").await.is_err());
    assert!(registry
        .logs(Some(&main), "api", LogQuery::default())
        .await
        .is_err());
    assert!(registry.stop(Some(&ankylo), "api").await.is_err());
    assert_eq!(
        registry.stop(Some(&bronto), "api").await.unwrap().state,
        State::Killed
    );

    let mut same = launch("exec sleep 30", home.path());
    same.owner = Some(main.clone());
    same.name = Some("web".into());
    assert!(matches!(registry.start(same), Err(AppError::Conflict(_))));

    assert_eq!(
        registry.stop_conversation("desktop", reason::RESET).await,
        1
    );
    assert_eq!(
        registry.get(None, &main_id).unwrap().stop_reason.as_deref(),
        Some(reason::RESET)
    );
    registry.shutdown().await;
}

#[tokio::test]
async fn a_restart_stops_the_groups_a_crashed_server_left_running() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("bg");
    let crashed = BackgroundProcesses::new(root.clone());
    let started = crashed.start(launch("exec sleep 60", home.path())).unwrap();
    let pid = started.pid.unwrap() as i32;
    assert!(root.join(RECORDS).exists());
    // The old registry is never shut down, as when the server crashes.
    let _restarted = BackgroundProcesses::new(root.clone());
    assert!(gone(pid).await, "the leftover process kept running");
    assert!(!root.join(RECORDS).exists());
}

#[test]
fn output_keeps_a_bounded_ring_and_reads_in_pages() {
    let mut output = Output::default();
    let long = "x".repeat(LINE_MAX_BYTES * 2);
    output.push(Stream::Stdout, &long);
    let page = output.select(&Selection::default());
    assert!(page.lines[0].text.len() < LINE_MAX_BYTES + 32);
    assert!(page.lines[0].text.ends_with("bytes]"));

    let mut output = Output::default();
    for n in 0..OUTPUT_MAX_LINES + 10 {
        output.push(Stream::Stdout, &format!("line {n}"));
    }
    let from_start = output.select(&Selection {
        since: Some(0),
        ..Selection::default()
    });
    assert_eq!(from_start.dropped, 10);
    assert_eq!(from_start.lines[0].seq, 10);
    assert_eq!(from_start.lines.len(), PAGE_MAX_LINES);
    assert!(from_start.truncated);
    assert_eq!(from_start.next, 10 + PAGE_MAX_LINES as u64);
    let tail = output.select(&Selection {
        tail: Some(3),
        ..Selection::default()
    });
    assert_eq!(
        tail.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>(),
        [
            format!("line {}", OUTPUT_MAX_LINES + 7),
            format!("line {}", OUTPUT_MAX_LINES + 8),
            format!("line {}", OUTPUT_MAX_LINES + 9)
        ]
    );
    assert_eq!(tail.next, (OUTPUT_MAX_LINES + 10) as u64);

    let mut output = Output::default();
    let wide = "y".repeat(LINE_MAX_BYTES);
    for _ in 0..(OUTPUT_MAX_BYTES / LINE_MAX_BYTES + 5) {
        output.push(Stream::Stderr, &wide);
    }
    let all = output.select(&Selection {
        since: Some(0),
        ..Selection::default()
    });
    assert_eq!(all.dropped, 5);
    assert!(all.lines.iter().map(|l| l.text.len()).sum::<usize>() <= PAGE_MAX_BYTES);
}

#[test]
fn words_after_the_separator_become_one_shell_command() {
    assert_eq!(command_from_words(&["npm run dev".into()]), "npm run dev");
    assert_eq!(
        command_from_words(&["sh".into(), "-c".into(), "echo it's ready".into()]),
        r"sh -c 'echo it'\''s ready'"
    );
    assert_eq!(
        command_from_words(&[
            "cargo".into(),
            "run".into(),
            "--".into(),
            "--port=8080".into()
        ]),
        "cargo run -- --port=8080"
    );
}

#[test]
fn bash_points_backgrounded_commands_at_rushdino_process() {
    for command in [
        "npm run dev &",
        "python -m http.server 8000 >/tmp/log 2>&1 &",
        "python -m http.server 8000 &\necho started",
        "npm run dev & sleep 1",
        "nohup ./server",
        "./server & disown",
        "setsid ./watch.sh",
        "cat <<'EOF'\n&data\nEOF\nserver &",
        "cat <<'EOF'\n&data\nEOF\nnohup server",
        "cat <<'EOF' &\ntext\nEOF",
    ] {
        let hint = backgrounding_hint(command).unwrap_or_else(|| panic!("{command}"));
        assert!(hint.contains("process:"), "{hint}");
    }
    for command in [
        "cargo build && cargo test",
        "make 2>&1",
        "cmd &> /tmp/out.log",
        "cmd |& cat",
        "echo foo\\&bar",
        "echo ok # trailing & in comment",
        "echo 'nohup &'",
        "curl 'http://x/?a=1&b=2'",
        "ls | grep nohup.txt",
        "true || false",
        "cat >> tests.rs <<'RS'\nlet value = &app;\nRS\ngit diff --check",
    ] {
        assert!(backgrounding_hint(command).is_none(), "{command}");
    }
}

#[tokio::test]
async fn a_background_process_gets_the_agent_shell_path() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let started = registry
        .start(launch("printf '%s\\n' \"$PATH\"", home.path()))
        .unwrap();
    let ended = registry
        .wait(
            None,
            &started.id,
            WaitQuery {
                timeout_secs: Some(5),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(ended.outcome, WaitResult::Exited);
    let expected = crate::shell_runner::shell_path();
    assert!(
        ended
            .tail
            .iter()
            .any(|line| std::ffi::OsStr::new(&line.text) == expected),
        "{:?} lacks {expected:?}",
        ended.tail
    );
}

#[tokio::test]
async fn has_running_tracks_active_processes_until_stopped() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    assert!(!registry.has_running());

    let started = registry.start(launch("sleep 30", home.path())).unwrap();
    assert!(registry.has_running());

    registry.stop(None, &started.id).await.unwrap();
    assert!(!registry.has_running());
}

#[tokio::test]
async fn running_json_writes_atomically_without_leaving_temp_files() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("bg");
    let registry = BackgroundProcesses::new(root.clone());
    let started = registry.start(launch("sleep 30", home.path())).unwrap();

    let running_path = root.join(RECORDS);
    assert!(running_path.exists());
    let raw = std::fs::read_to_string(&running_path).unwrap();
    let records: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
    assert!(
        records
            .iter()
            .any(|r| r["id"] == started.id && r["pgid"].as_u64() == started.pid.map(u64::from)),
        "expected {started:?} in {records:?}"
    );

    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");

    registry.stop(None, &started.id).await.unwrap();
}

#[tokio::test]
async fn a_restart_stops_group_even_after_leader_exits() {
    use std::io::Read;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;

    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("bg");
    std::fs::create_dir_all(&root).unwrap();

    let id = "proc_exitedleader";
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", "sleep 60 >/dev/null 2>&1 & echo $!"])
        .current_dir(home.path())
        .env(MARKER_ENV, id)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0);

    let mut leader = cmd.spawn().unwrap();
    let leader_pid = leader.id() as i32;
    let mut out = String::new();
    leader
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    let child_pid: i32 = out.trim().parse().expect("child pid printed by shell");
    let _ = leader.wait();

    assert!(
        gone(leader_pid).await,
        "shell leader {leader_pid} should exit after spawning child"
    );
    assert!(
        alive(child_pid),
        "child process {child_pid} should still be alive before restart reap"
    );

    let records = serde_json::json!([{
        "id": id,
        "pgid": leader_pid,
        "started": chrono::Utc::now().timestamp(),
    }]);
    std::fs::write(root.join(RECORDS), records.to_string()).unwrap();

    let _restarted = BackgroundProcesses::new(root.clone());

    assert!(
        gone(child_pid).await,
        "orphan group member {child_pid} should be reaped on restart"
    );
    assert!(!root.join(RECORDS).exists());
}

#[tokio::test]
async fn idle_timeout_stops_silent_process_and_resets_on_output() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));

    let mut silent = launch("sleep 30", home.path());
    silent.idle_timeout = Some(Duration::from_secs(1));
    let silent = registry.start(silent).unwrap();
    let waited = registry
        .wait(
            None,
            &silent.id,
            WaitQuery {
                for_output: None,
                since: None,
                timeout_secs: Some(5),
            },
        )
        .await
        .unwrap();
    assert_eq!(waited.outcome, WaitResult::Exited);
    assert_eq!(waited.process.state, State::Killed);
    assert_eq!(waited.process.stop_reason.as_deref(), Some(reason::IDLE));

    let mut chatty = launch(
        "i=0; while [ $i -lt 4 ]; do echo tick-$i; i=$((i+1)); sleep 0.4; done; sleep 30",
        home.path(),
    );
    chatty.idle_timeout = Some(Duration::from_secs(1));
    let chatty = registry.start(chatty).unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        registry.get(None, &chatty.id).unwrap().state,
        State::Running,
        "periodic output should keep resetting the 1s idle timer past 1.2s"
    );

    let waited = registry
        .wait(
            None,
            &chatty.id,
            WaitQuery {
                for_output: None,
                since: None,
                timeout_secs: Some(5),
            },
        )
        .await
        .unwrap();
    assert_eq!(waited.outcome, WaitResult::Exited);
    assert_eq!(waited.process.state, State::Killed);
    assert_eq!(waited.process.stop_reason.as_deref(), Some(reason::IDLE));
}

#[tokio::test]
async fn process_persists_bounded_log_file_with_private_mode_and_cleans_on_restart() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("bg");
    let registry = BackgroundProcesses::new(root.clone());

    let started = registry
        .start(launch(
            "i=0; while [ $i -lt 20 ]; do echo log-line-$i; i=$((i+1)); done",
            home.path(),
        ))
        .unwrap();
    let waited = registry
        .wait(
            None,
            &started.id,
            WaitQuery {
                timeout_secs: Some(5),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(waited.outcome, WaitResult::Exited);

    let log_path = root.join(format!("{}.log", started.id));
    assert!(log_path.exists(), "log file should exist at {log_path:?}");
    let contents = std::fs::read_to_string(&log_path).unwrap();
    assert!(contents.contains("[out] log-line-0\n"), "{contents}");
    assert!(contents.contains("[out] log-line-19\n"), "{contents}");
    assert!(contents.len() <= OUTPUT_MAX_BYTES);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&log_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    drop(registry);
    let _restarted = BackgroundProcesses::new(root.clone());
    assert!(
        !log_path.exists(),
        "stale log file should be removed on registry restart"
    );
}

#[tokio::test]
async fn process_emits_and_finishes_process_trace_span() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::memory_pool()
            .await
            .expect("in-memory sqlite"),
    );
    let tracer = crate::tracing::TraceStore::new(pool.clone(), Vec::new(), 4096, 64);

    let trace_id = uuid::Uuid::new_v4().to_string();
    let parent_span_id = uuid::Uuid::new_v4().to_string();
    tracer.record(SpanRecord {
        span_id: parent_span_id.clone(),
        trace_id: trace_id.clone(),
        parent_span_id: None,
        kind: SpanKind::ToolCall,
        name: "background_process".to_owned(),
        status: SpanStatus::Running,
        conversation_id: Some("conv-1".to_owned()),
        agent_id: Some("main".to_owned()),
        epoch_id: None,
        failure_class: None,
        attributes_json: None,
        retention_pin: false,
        provider: None,
        model: None,
        auth_method: None,
        prompt_tokens: None,
        completion_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        cost_micro_usd: None,
        duration_ms: None,
        input_excerpt: None,
        output_excerpt: None,
        started_at: chrono::Utc::now().to_rfc3339(),
        ended_at: None,
    });

    let mut caller = agent("main", "conv-1");
    caller.trace = Some(trace_id.clone());
    caller.span = Some(parent_span_id.clone());

    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let mut start = launch("echo traced-ok", home.path());
    start.name = Some("traced-proc".to_owned());
    start.owner = Some(caller);
    start.tracer = Some(tracer);

    let view = registry.start(start).unwrap();
    let waited = registry
        .wait(
            None,
            &view.id,
            WaitQuery {
                timeout_secs: Some(5),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(waited.outcome, WaitResult::Exited);

    type SpanRow = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let mut row = None;
    for _ in 0..20 {
        let fetched: Option<SpanRow> = sqlx::query_as(
            "SELECT kind, status, parent_span_id, ended_at, output_excerpt \
                 FROM trace_spans WHERE trace_id = ?1 AND kind = 'process'",
        )
        .bind(&trace_id)
        .fetch_optional(pool.as_ref())
        .await
        .unwrap();
        if fetched.as_ref().is_some_and(|r| r.3.is_some()) {
            row = fetched;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (kind, status, parent, ended_at, output_excerpt) =
        row.expect("process span should be recorded and finished");
    assert_eq!(kind, "process");
    assert_eq!(status, "ok");
    assert_eq!(parent.as_deref(), Some(parent_span_id.as_str()));
    assert!(ended_at.is_some());
    assert_eq!(output_excerpt.as_deref(), Some("traced-ok"));
}

#[tokio::test]
async fn concurrent_starts_serialize_duplicate_name_checks_and_running_json() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("bg");
    let registry = BackgroundProcesses::new(root.clone());

    let mut handles = Vec::new();
    for _ in 0..8 {
        let reg = registry.clone();
        let dir = home.path().to_path_buf();
        handles.push(tokio::task::spawn_blocking(move || {
            let mut l = launch("sleep 30", &dir);
            l.name = Some("same-name".to_owned());
            reg.start(l)
        }));
    }
    let mut ok = 0;
    let mut conflicts = 0;
    for handle in handles {
        match handle.await.unwrap() {
            Ok(_) => ok += 1,
            Err(AppError::Conflict(_)) => conflicts += 1,
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
    assert_eq!(ok, 1, "exactly one concurrent named start may succeed");
    assert_eq!(conflicts, 7);

    let raw = std::fs::read_to_string(root.join(RECORDS)).unwrap();
    let records: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
    assert_eq!(records.len(), 1);

    registry.shutdown().await;
}

// Failure cases: a bot's background process sees a credential the server was started with, or
// loses its home folder; the operator's own process loses its environment.
#[tokio::test]
async fn a_bots_process_starts_without_the_servers_credentials() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let name = format!("RUSHDINO_TEST_{}_TOKEN", uuid::Uuid::new_v4().simple());
    std::env::set_var(&name, "leaked");
    let print =
        format!("printf '%s|%s\\n' \"${{{name}:-none}}\" \"${{HOME:-none}}\"; exec sleep 30");

    let mut bot = launch(&print, home.path());
    bot.name = Some("bot".into());
    bot.owner = Some(agent("bronto", "desktop"));
    registry.start(bot).unwrap();
    let mut operator = launch(&print, home.path());
    operator.name = Some("operator".into());
    registry.start(operator).unwrap();

    let home_var = std::env::var("HOME").unwrap_or_else(|_| "none".into());
    let bot_line = registry
        .wait(None, "bot", wait_for("\\|", 10))
        .await
        .unwrap()
        .line
        .unwrap()
        .text;
    assert_eq!(bot_line, format!("none|{home_var}"));
    let operator_line = registry
        .wait(None, "operator", wait_for("\\|", 10))
        .await
        .unwrap()
        .line
        .unwrap()
        .text;
    assert_eq!(operator_line, format!("leaked|{home_var}"));
    std::env::remove_var(&name);
    registry.stop_all("test over").await;
}
