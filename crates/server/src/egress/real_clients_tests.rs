//! An eval of the egress proxy with the tools bots really run, on the real internet: each
//! command goes the way a bot's `bash` goes (the broker, the OS guard, the bot's proxy port),
//! and must work as it would without the proxy while its hosts land in `egress_hosts`.
//!
//! It needs the network and `curl`, `git`, `python3 -m pip`, `npm` and `cargo`, so it only runs
//! when asked: `cargo test -p rushdino-server --lib egress::real_clients -- --ignored --nocapture`.
//! A tool that is not installed is reported and skipped.

use std::{path::Path, sync::Arc, time::Instant};

use rushdino_agent::{caller::Caller, ShellExecRequest, ShellExecutor};
use tokio_util::sync::CancellationToken;

use super::*;

const BOT: &str = "eval-bot";

/// Variables of a machine that already routes some tools through another proxy; a bot's
/// command on such a machine would go around RushDino's. Cleared so the eval sees each tool's
/// own behavior with only `HTTP(S)_PROXY` set, as on a plain Mac.
const OTHER_PROXY_SETTINGS: &str = "unset npm_config_https_proxy npm_config_proxy \
     npm_config_noproxy YARN_HTTPS_PROXY YARN_HTTP_PROXY GLOBAL_AGENT_HTTPS_PROXY \
     GLOBAL_AGENT_HTTP_PROXY ALL_PROXY all_proxy";

struct Case {
    name: &'static str,
    tool: &'static str,
    command: &'static str,
    /// Hosts the command must reach through the proxy, with their verdict.
    hosts: &'static [(&'static str, u16, &'static str)],
}

const CASES: &[Case] = &[
    Case {
        name: "curl https",
        tool: "curl",
        command: "curl -fsS -o /dev/null -w '%{http_code}' https://github.com/",
        hosts: &[("github.com", 443, "known")],
    },
    Case {
        name: "curl http",
        tool: "curl",
        command: "curl -fsS -o /dev/null -w '%{http_code}' http://github.com/",
        hosts: &[("github.com", 80, "known")],
    },
    Case {
        name: "git clone https",
        tool: "git",
        command: "git clone -q --depth 1 https://github.com/octocat/Hello-World.git hello \
                  && test -f hello/README && echo cloned",
        hosts: &[("github.com", 443, "known")],
    },
    Case {
        name: "pip download",
        tool: "python3",
        command: "python3 -m pip download -q --no-deps --no-cache-dir \
                  --disable-pip-version-check -d pip-dl six==1.16.0 && ls pip-dl",
        hosts: &[
            ("pypi.org", 443, "known"),
            ("files.pythonhosted.org", 443, "known"),
        ],
    },
    Case {
        name: "npm install",
        tool: "npm",
        command: "mkdir -p npm-app && cd npm-app && echo '{\"name\":\"eval\",\"version\":\"1.0.0\"}' \
                  > package.json && npm install --no-audit --no-fund --silent \
                  --cache ../npm-cache is-number@7.0.0 && ls node_modules",
        hosts: &[("registry.npmjs.org", 443, "known")],
    },
    Case {
        name: "cargo fetch",
        tool: "cargo",
        command: "mkdir -p crate/src && cd crate && printf '[package]\\nname = \"eval\"\\n\
                  version = \"0.1.0\"\\nedition = \"2021\"\\n[dependencies]\\nitoa = \"=1.0.11\"\\n' \
                  > Cargo.toml && touch src/lib.rs && CARGO_HOME=\"$PWD/../cargo-home\" \
                  cargo fetch -q && echo fetched",
        hosts: &[
            ("index.crates.io", 443, "known"),
            ("static.crates.io", 443, "known"),
        ],
    },
];

/// Node's built-in `fetch`: required to come through when the proxy offers
/// `NODE_USE_ENV_PROXY` (Node 24 and later), reported otherwise. It runs before any case that
/// reaches the same host, so a row for that host is its own.
const NODE_FETCH: &[Case] = &[Case {
    name: "node fetch",
    tool: "node",
    command:
        "node -e \"fetch('https://registry.npmjs.org/is-number').then(r => console.log(r.status))\"",
    hosts: &[("registry.npmjs.org", 443, "known")],
}];

fn installed(tool: &str) -> bool {
    std::process::Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .output()
        .is_ok_and(|output| output.status.success())
}

fn request(workspace: &Path, runtime_home: &Path, command: String) -> ShellExecRequest {
    ShellExecRequest {
        command,
        workspace: workspace.to_path_buf(),
        runtime_home: runtime_home.to_path_buf(),
        workspace_fenced: false,
        host_cwd: None,
        timeout_secs: 300,
        session_id: None,
        conversation_id: None,
        run_id: None,
        caller: Some(Caller {
            actor: BOT.into(),
            ..Default::default()
        }),
        os_guard: true,
    }
}

#[tokio::test]
#[ignore = "reaches the internet and needs curl, git, pip, npm and cargo; run with --ignored"]
async fn real_tools_work_through_the_proxy_and_their_hosts_are_recorded() {
    let home = tempfile::tempdir().unwrap();
    let workspace = home.path().join("work");
    let runtime_home = home.path().join("runtime");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&runtime_home).unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    let egress = Arc::new(EgressProxy::with_enabled(pool.clone(), true));
    let cancel = CancellationToken::new();
    let running = egress.clone();
    let token = cancel.clone();
    tokio::spawn(async move { running.run(token).await });
    while egress.env_for(BOT).await.is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let broker = crate::broker::LocalSystemBroker::new(
        crate::input_request_gate::InputRequestGate::for_tests(),
        Arc::new(rushdino_agent::AgentRuntime::new(pool.clone())),
    )
    .with_egress(egress.clone());

    let node_env_proxy = egress
        .env_for(BOT)
        .await
        .iter()
        .any(|(name, _)| name == "NODE_USE_ENV_PROXY");
    let mut failures = Vec::new();
    for case in NODE_FETCH.iter().filter(|case| installed(case.tool)) {
        let command = format!("{OTHER_PROXY_SETTINGS}; {}", case.command);
        let output = broker
            .execute_shell(request(&workspace, &runtime_home, command))
            .await;
        egress.flush().await;
        let recorded = list(&pool, Some(BOT), None, 1000).await.unwrap();
        let seen = case.hosts.iter().all(|(host, port, _)| {
            recorded
                .iter()
                .any(|row| row.host == *host && row.port == i64::from(*port))
        });
        let exit = output.map_or_else(|error| error.to_string(), |output| output.exit_status);
        let label = match (seen, node_env_proxy) {
            (true, _) => "PASS",
            (false, true) => {
                failures.push(case.name);
                "FAIL"
            }
            (false, false) => "MISS",
        };
        eprintln!(
            "{label}  {:<16} {} (NODE_USE_ENV_PROXY {}, {exit})",
            case.name,
            if seen {
                "went through the proxy"
            } else {
                "went around the proxy"
            },
            if node_env_proxy {
                "set"
            } else {
                "not set: node is older than 24"
            },
        );
    }

    for case in CASES {
        if !installed(case.tool) {
            eprintln!("SKIP  {:<16} {} is not installed", case.name, case.tool);
            continue;
        }
        let started = Instant::now();
        let command = format!("{OTHER_PROXY_SETTINGS}; set -e; {}", case.command);
        let result = broker
            .execute_shell(request(&workspace, &runtime_home, command))
            .await;
        let seconds = started.elapsed().as_secs_f32();
        egress.flush().await;
        let recorded = list(&pool, Some(BOT), None, 1000).await.unwrap();
        let missing: Vec<String> = case
            .hosts
            .iter()
            .filter(|(host, port, verdict)| {
                !recorded.iter().any(|row| {
                    row.host == *host && row.port == i64::from(*port) && row.verdict == *verdict
                })
            })
            .map(|(host, port, verdict)| format!("{host}:{port} ({verdict})"))
            .collect();
        match result {
            Ok(output) if output.exit_status.contains("exit status: 0") && missing.is_empty() => {
                eprintln!(
                    "PASS  {:<16} {seconds:>5.1}s  {}",
                    case.name,
                    output.stdout.trim().lines().last().unwrap_or("")
                );
            }
            Ok(output) => {
                eprintln!(
                    "FAIL  {:<16} {seconds:>5.1}s  {}  missing hosts: {missing:?}\n      stderr: {}",
                    case.name,
                    output.exit_status,
                    output.stderr.trim()
                );
                failures.push(case.name);
            }
            Err(error) => {
                eprintln!("FAIL  {:<16} {error}", case.name);
                failures.push(case.name);
            }
        }
    }

    // A background process gets its environment the way `background_process` gives it: from
    // the broker's launch for the bot.
    let caller = Caller {
        actor: BOT.into(),
        ..Default::default()
    };
    let before = github_connections(&pool).await;
    let launch = broker
        .prepare_shell(&request(&workspace, &runtime_home, String::new()))
        .await
        .unwrap();
    let processes = rushdino_agent::background_processes::BackgroundProcesses::new(
        home.path().join("background-processes"),
    );
    let started = processes
        .start(rushdino_agent::background_processes::Launch {
            command: format!(
                "{OTHER_PROXY_SETTINGS}; curl -fsS -o /dev/null -w '%{{http_code}}' https://github.com/"
            ),
            cwd: launch.cwd,
            env: launch.env,
            name: None,
            lifetime: None,
            idle_timeout: None,
            owner: Some(caller.clone()),
            tracer: None,
            guard: Some(rushdino_agent::shell_runner::ShellGuard::open(&runtime_home)),
        })
        .unwrap();
    let waited = processes
        .wait(
            Some(&caller),
            &started.id,
            rushdino_agent::background_processes::WaitQuery {
                timeout_secs: Some(120),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    egress.flush().await;
    let after = github_connections(&pool).await;
    if after > before {
        eprintln!(
            "PASS  {:<16} {:?}, github.com:443 seen again",
            "background curl", waited.outcome
        );
    } else {
        eprintln!(
            "FAIL  {:<16} {:?}, no new connection recorded",
            "background curl", waited.outcome
        );
        failures.push("background curl");
    }

    eprintln!("\nrecorded for {BOT}:");
    for row in list(&pool, Some(BOT), None, 1000).await.unwrap() {
        eprintln!(
            "  {}:{}  {}  {} connection(s)",
            row.host, row.port, row.verdict, row.connections
        );
    }
    let events = rushdino_common::security_log::list(&pool, Some("egress_new_host"), None, 100)
        .await
        .unwrap();
    eprintln!("security log: {} egress_new_host event(s)", events.len());
    for event in &events {
        eprintln!("  {} {}", event.subject, event.detail);
    }
    cancel.cancel();
    assert!(failures.is_empty(), "failed: {failures:?}");
}

async fn github_connections(pool: &sqlx::SqlitePool) -> i64 {
    list(pool, Some(BOT), None, 1000)
        .await
        .unwrap()
        .iter()
        .filter(|row| row.host == "github.com" && row.port == 443)
        .map(|row| row.connections)
        .sum()
}
