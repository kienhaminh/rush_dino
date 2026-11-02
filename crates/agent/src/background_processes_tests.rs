use std::time::Duration;

use super::*;
use crate::background_process_output::{
    OUTPUT_MAX_BYTES, OUTPUT_MAX_LINES, PAGE_MAX_BYTES, PAGE_MAX_LINES,
};

fn launch(command: &str, cwd: &Path) -> Launch {
    Launch {
        command: command.to_owned(),
        cwd: cwd.to_path_buf(),
        fence: None,
        env: Vec::new(),
        name: None,
        lifetime: None,
        owner: None,
        caller_token: None,
    }
}

fn agent(actor: &str, project: Option<&str>, conversation: &str) -> Caller {
    Caller {
        actor: actor.to_owned(),
        conversation: Some(conversation.to_owned()),
        project: project.map(str::to_owned),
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
async fn the_kill_switch_stops_every_process() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let (engaged, rx) = watch::channel(None);
    registry.watch_kill_switch(rx);
    let mut ids = Vec::new();
    for actor in ["main", "bronto"] {
        let mut start = launch("exec sleep 30", home.path());
        start.owner = Some(agent(actor, None, "desktop"));
        ids.push(registry.start(start).unwrap().id);
    }
    ids.push(
        registry
            .start(launch("exec sleep 30", home.path()))
            .unwrap()
            .id,
    );
    engaged.send(Some(StdInstant::now())).unwrap();
    for id in &ids {
        let outcome = registry
            .wait(
                None,
                id,
                WaitQuery {
                    timeout_secs: Some(10),
                    ..WaitQuery::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            outcome.process.stop_reason.as_deref(),
            Some(reason::KILL_SWITCH)
        );
    }
}

#[tokio::test]
async fn agents_see_their_own_and_their_projects_processes_and_the_operator_sees_all() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let start_as = |caller: Option<Caller>, name: &str| {
        let mut start = launch("exec sleep 30", home.path());
        start.owner = caller;
        start.name = Some(name.to_owned());
        registry.start(start).unwrap().id
    };
    let main = agent("main", None, "desktop");
    let bronto = agent("bronto", Some("p1"), "inbox-bronto");
    let ankylo = agent("ankylo", Some("p1"), "inbox-ankylo");
    let other = agent("raptor", Some("p2"), "inbox-raptor");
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
    assert_eq!(names(Some(&ankylo)), ["api"]);
    assert_eq!(names(Some(&other)), ["db"]);

    assert!(registry.get(Some(&main), &bronto_id).is_err());
    assert!(registry.stop(Some(&other), "api").await.is_err());
    assert!(registry
        .logs(Some(&main), "api", LogQuery::default())
        .await
        .is_err());
    assert_eq!(
        registry.stop(Some(&ankylo), "api").await.unwrap().state,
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
        "nohup ./server",
        "./server & disown",
        "setsid ./watch.sh",
    ] {
        let hint = backgrounding_hint(command).unwrap_or_else(|| panic!("{command}"));
        assert!(hint.contains("rushdino process start"), "{hint}");
    }
    for command in [
        "cargo build && cargo test",
        "make 2>&1",
        "echo 'nohup &'",
        "curl 'http://x/?a=1&b=2'",
        "ls | grep nohup.txt",
        "true || false",
    ] {
        assert!(backgrounding_hint(command).is_none(), "{command}");
    }
}

#[tokio::test]
async fn a_process_holds_its_caller_token_until_it_ends_and_never_shows_it() {
    let home = tempfile::tempdir().unwrap();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let tokens = crate::caller_tokens::CallerTokens::new();
    let caller = agent("bronto", None, "desktop");

    let token = tokens.issue(caller.clone(), Duration::from_secs(60));
    let secret = token.secret().to_owned();
    let mut start = launch(
        "echo \"token=$RUSHDINO_CALLER_TOKEN\"; echo ready; exec sleep 30",
        home.path(),
    );
    start.name = Some("dev".into());
    start.owner = Some(caller.clone());
    start.env = vec![(
        crate::caller_tokens::CALLER_TOKEN_ENV.into(),
        secret.clone(),
    )];
    start.caller_token = Some(token);
    registry.start(start).unwrap();
    let ready = registry
        .wait(Some(&caller), "dev", wait_for("^ready$", 10))
        .await
        .unwrap();
    assert_eq!(ready.outcome, WaitResult::Matched);
    assert_eq!(tokens.resolve(&secret), Some(caller.clone()));
    let page = registry
        .logs(Some(&caller), "dev", LogQuery::default())
        .await
        .unwrap();
    let texts: Vec<&str> = page.page.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(
        texts.contains(&"token=[REDACTED:caller_token]"),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|t| t.contains(&secret)), "{texts:?}");

    registry.stop(Some(&caller), "dev").await.unwrap();
    assert_eq!(
        tokens.resolve(&secret),
        None,
        "a stopped process kept its token"
    );

    // A process that exits by itself revokes its token too.
    let token = tokens.issue(caller.clone(), Duration::from_secs(60));
    let secret = token.secret().to_owned();
    let mut start = launch("true", home.path());
    start.owner = Some(caller.clone());
    start.caller_token = Some(token);
    let started = registry.start(start).unwrap();
    let mut changes = registry
        .find(Some(&caller), &started.id)
        .unwrap()
        .changed
        .subscribe();
    for _ in 0..50 {
        if tokens.resolve(&secret).is_none() {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_millis(100), changes.changed()).await;
    }
    panic!("an exited process kept its token");
}

/// A fenced process cannot read the runtime's credentials or write outside its roots, and writes in
/// its workspace (ADR 0018, 0060).
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_fenced_process_keeps_the_runtime_state_closed() {
    if crate::seatbelt::shell_fence().is_none() {
        return;
    }
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
    std::fs::create_dir_all(&base).unwrap();
    let root = tempfile::tempdir_in(&base).unwrap();
    let root = root.path().canonicalize().unwrap();
    let (home, workspace, outside) = (root.join("home"), root.join("ws"), root.join("out"));
    for dir in [&home, &workspace, &outside] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(
        home.join("credentials.toml"),
        "api_secret = \"bg-secret\"\n",
    )
    .unwrap();
    let registry = BackgroundProcesses::new(root.join("bg"));
    let mut start = launch(
        &format!(
            "cat {home}/cred* || echo read-refused; \
             echo x > {out}/escaped || echo write-refused; \
             echo ok > made && echo wrote-workspace; echo done",
            home = home.display(),
            out = outside.display()
        ),
        &workspace,
    );
    start.fence = Some(crate::seatbelt::Fence::for_workspace(
        &workspace,
        &home,
        &[],
    ));
    let started = registry.start(start).unwrap();
    assert!(started.fenced);
    registry
        .wait(None, &started.id, wait_for("^done$", 10))
        .await
        .unwrap();
    let page = registry
        .logs(None, &started.id, LogQuery::default())
        .await
        .unwrap();
    let text: Vec<&str> = page
        .page
        .lines
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert!(
        !text.iter().any(|line| line.contains("bg-secret")),
        "{text:?}"
    );
    for expected in ["read-refused", "write-refused", "wrote-workspace"] {
        assert!(text.contains(&expected), "{expected}: {text:?}");
    }
    assert!(!outside.join("escaped").exists());
    assert!(workspace.join("made").exists());
}

#[tokio::test]
async fn rapid_engage_and_release_still_stops_running_processes() {
    let home = tempfile::tempdir().unwrap();
    let safety = crate::safety::test_safety().await;
    let events = safety.kill_switch.subscribe_engagements();
    let registry = BackgroundProcesses::new(home.path().join("bg"));
    let process = registry
        .start(launch("exec sleep 30", home.path()))
        .unwrap();
    safety.kill_switch.set(true, "test").await.unwrap();
    safety.kill_switch.set(false, "test").await.unwrap();
    let later = registry
        .start(launch("exec sleep 30", home.path()))
        .unwrap();
    registry.watch_kill_switch(events);
    let outcome = registry
        .wait(
            None,
            &process.id,
            WaitQuery {
                timeout_secs: Some(10),
                ..WaitQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.process.stop_reason.as_deref(),
        Some(reason::KILL_SWITCH)
    );
    assert_eq!(
        registry.find(None, &later.id).unwrap().status().state,
        State::Running
    );
    registry.stop(None, &later.id).await.unwrap();
}
