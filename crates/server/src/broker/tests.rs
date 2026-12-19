//! Runtime broker guardrails: absence of caller-token env vars and mission folder checks.
use std::{path::Path, sync::Arc};

use rushdino_agent::{caller::Caller, ShellExecRequest, ShellExecutor};

use super::LocalSystemBroker;

async fn broker(home: &Path) -> (Arc<sqlx::SqlitePool>, LocalSystemBroker) {
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.join("data.db"))
            .await
            .expect("open db"),
    );
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(pool.clone()));
    (
        pool,
        LocalSystemBroker::new(
            crate::input_request_gate::InputRequestGate::for_tests(),
            runtime,
        ),
    )
}

#[tokio::test]
async fn teammate_questions_follow_root_chat_and_resolve_only_their_request() {
    use rushdino_agent::{
        runtime_context::{RootChat, ToolExecutionContext},
        tool_contract::Tool,
        tools::request_user_input::RequestUserInputTool,
        InputRequestResult,
    };
    use serde_json::json;

    let home = tempfile::tempdir().unwrap();
    let (_, broker) = broker(home.path()).await;
    let gate = broker.input_request_gate.clone();
    let tool = Arc::new(RequestUserInputTool::new(Arc::new(broker)));
    let ask = |actor: &'static str, conversation: &'static str, run: &'static str| {
        let tool = tool.clone();
        tokio::spawn(async move {
            let ctx = ToolExecutionContext {
                actor_id: actor.into(),
                session_id: Some(format!("inbox-{actor}")),
                conversation_id: Some(format!("inbox-{actor}")),
                run_id: Some(run.into()),
                root_chat: Some(RootChat {
                    session_id: Some(conversation.into()),
                    conversation_id: conversation.into(),
                }),
                ..Default::default()
            };
            tool.execute_with_context(
                &ctx,
                json!({"kind": "question", "prompt": "Continue?", "type": "boolean", "required": true}),
            )
            .await
            .unwrap()
        })
    };
    let first = ask("builder", "chat-1", "run-1");
    let second = ask("reviewer", "chat-2", "run-2");
    for _ in 0..2000 {
        if gate.list_pending().len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    let a = gate.list_pending_for_conversation("chat-1");
    let b = gate.list_pending_for_conversation("chat-2");
    assert_eq!((a.len(), b.len()), (1, 1));
    assert_eq!(a[0].agent_id.as_deref(), Some("builder"));
    assert_eq!(b[0].agent_id.as_deref(), Some("reviewer"));
    gate.resolve(
        &a[0].request_id,
        InputRequestResult::submitted(json!({"answer": true})),
    )
    .unwrap();
    let first_result: serde_json::Value = serde_json::from_str(&first.await.unwrap()).unwrap();
    assert_eq!(first_result["values"]["answer"], true);
    assert!(gate.has_pending(&b[0].request_id));
    gate.resolve(&b[0].request_id, InputRequestResult::cancelled())
        .unwrap();
    let second_result: serde_json::Value = serde_json::from_str(&second.await.unwrap()).unwrap();
    assert_eq!(second_result["status"], "cancelled");
    assert!(second_result.get("values").is_none());
}

fn request(
    home: &Path,
    command: &str,
    caller: Option<Caller>,
    timeout_secs: u64,
) -> ShellExecRequest {
    // The OS guard on macOS refuses a runtime home that does not exist.
    let runtime_home = home.join("runtime");
    let _ = std::fs::create_dir_all(&runtime_home);
    ShellExecRequest {
        workspace_fenced: false,
        command: command.to_owned(),
        workspace: home.to_path_buf(),
        runtime_home,
        host_cwd: None,
        timeout_secs,
        session_id: None,
        conversation_id: caller.as_ref().and_then(|c| c.conversation.clone()),
        run_id: None,
        caller,
        os_guard: true,
    }
}

fn bronto() -> Caller {
    Caller {
        actor: "bronto".into(),
        conversation: Some("desktop".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn agent_and_operator_shells_never_receive_caller_token_or_endpoint_env() {
    let home = tempfile::tempdir().unwrap();
    let (_, broker) = broker(home.path()).await;
    for caller in [Some(bronto()), None] {
        let req = request(
            home.path(),
            "printf '%s:%s:%s' \"${RUSHDINO_CALLER_TOKEN:-none}\" \"${RUSHDINO_HOST:-none}\" \"${RUSHDINO_PORT:-none}\"",
            caller,
            10,
        );
        let result = broker.execute_shell(req).await.unwrap();
        assert_eq!(result.stdout, "none:none:none");
    }
}

#[tokio::test]
async fn prepare_shell_rejects_symlink_swapped_mission_folder_and_retired_mission() {
    let home = tempfile::tempdir().unwrap();
    let (pool, broker) = broker(home.path()).await;

    let target = home.path().join("target");
    std::fs::create_dir(&target).unwrap();
    let linked = home.path().join("linked");
    std::os::unix::fs::symlink(&target, &linked).unwrap();

    let mut swapped = request(&linked, "true", None, 10);
    swapped.workspace_fenced = true;
    let err = broker.prepare_shell(&swapped).await.unwrap_err();
    assert!(err.to_string().contains("now leads to"), "{err}");

    let real = home.path().join("project");
    std::fs::create_dir(&real).unwrap();
    let canonical = real.canonicalize().unwrap();
    let mission_id = format!("mission-{}", uuid::Uuid::new_v4());
    rushdino_agent::mission_folders::retire(pool.as_ref(), &mission_id)
        .await
        .unwrap();
    let mut retired = request(
        &canonical,
        "true",
        Some(Caller {
            mission_id: Some(mission_id),
            ..bronto()
        }),
        10,
    );
    retired.workspace_fenced = true;
    let err = broker.prepare_shell(&retired).await.unwrap_err();
    assert!(err.to_string().contains("was removed"), "{err}");
}

#[tokio::test]
async fn prepare_shell_rejects_fenced_cwd_outside_workspace() {
    let home = tempfile::tempdir().unwrap();
    let (_, broker) = broker(home.path()).await;

    let workspace = home.path().join("workspace");
    let nested = workspace.join("sub");
    let outside = home.path().join("outside");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let canonical_workspace = workspace.canonicalize().unwrap();
    let canonical_outside = outside.canonicalize().unwrap();

    // Absolute outside host_cwd must be rejected when fenced.
    let mut abs_escape = request(&canonical_workspace, "true", None, 10);
    abs_escape.workspace_fenced = true;
    abs_escape.host_cwd = Some(canonical_outside.clone());
    let err = broker.prepare_shell(&abs_escape).await.unwrap_err();
    assert!(
        err.to_string().contains("escapes fenced workspace"),
        "{err}"
    );

    // Relative parent traversal outside workspace must also be rejected when fenced.
    let mut rel_escape = request(&canonical_workspace, "true", None, 10);
    rel_escape.workspace_fenced = true;
    rel_escape.host_cwd = Some(std::path::PathBuf::from("../outside"));
    let err = broker.prepare_shell(&rel_escape).await.unwrap_err();
    assert!(
        err.to_string().contains("escapes fenced workspace"),
        "{err}"
    );

    // Subdirectory inside fenced workspace is allowed.
    let mut inside = request(&canonical_workspace, "true", None, 10);
    inside.workspace_fenced = true;
    inside.host_cwd = Some(std::path::PathBuf::from("sub"));
    let launch = broker.prepare_shell(&inside).await.unwrap();
    assert_eq!(launch.cwd, nested.canonicalize().unwrap());

    // Unfenced runs keep allowing outside host_cwd.
    let mut unfenced = request(&canonical_workspace, "true", None, 10);
    unfenced.workspace_fenced = false;
    unfenced.host_cwd = Some(canonical_outside.clone());
    let launch = broker.prepare_shell(&unfenced).await.unwrap();
    assert_eq!(launch.cwd, canonical_outside);
}

#[tokio::test]
async fn live_local_clis_reads_updated_config_store_and_discard_run_decisions_is_resilient() {
    use rushdino_agent::{
        InputFieldSpec, InputFieldType, InputRequest, InputRequestKind, InputRequestPayload,
        InputRequestResult, InputRequestSpec, UserInputBroker,
    };

    let home = tempfile::tempdir().unwrap();
    let config_path = home.path().join("config.toml");
    let credentials_path = home.path().join("credentials.toml");
    let initial = rushdino_common::AppConfig::default();
    initial.save_to_path(&config_path).unwrap();
    rushdino_common::CredentialsConfig::default()
        .save_to_path(&credentials_path)
        .unwrap();
    let store = Arc::new(crate::config_store::ConfigStore::new(
        config_path.clone(),
        credentials_path,
    ));

    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .expect("open db"),
    );
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(pool));
    let gate = crate::input_request_gate::InputRequestGate::for_tests_with_timeout(
        std::time::Duration::from_secs(2),
    );
    let broker =
        Arc::new(LocalSystemBroker::new(gate.clone(), runtime).with_config_store(store.clone()));

    // Updating local_clis in config_store is observed immediately by live_local_clis().
    let bin_dir = home.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let codex_bin = bin_dir.join("codex");
    std::fs::write(&codex_bin, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&codex_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let guard = store.lock_write().await.unwrap();
    let mut updated = guard.load_config().unwrap();
    updated.local_clis.bin_dirs = vec![bin_dir];
    guard.save_config(&updated).unwrap();
    drop(guard);
    assert_eq!(
        broker.live_local_clis().unwrap().locate_codex(),
        Some(codex_bin)
    );

    // discard_run_decisions cancels pending requests for the run even if another was resolved.
    let spec = InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Form,
        title: "Test".into(),
        description: None,
        submit_label: None,
        cancel_label: None,
        fields: vec![InputFieldSpec {
            name: "ok".into(),
            label: "Ok".into(),
            description: None,
            field_type: InputFieldType::Text,
            required: true,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options: Vec::new(),
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    };
    let req_a = tokio::spawn({
        let broker = broker.clone();
        let spec = spec.clone();
        async move {
            broker
                .request_user_input(InputRequest {
                    request_id: "r1".into(),
                    agent_id: None,
                    session_id: "s1".into(),
                    conversation_id: "c1".into(),
                    run_id: Some("run-x".into()),
                    payload: InputRequestPayload { spec },
                    computer: None,
                    approval: None,
                    paused: None,
                    created_at: chrono::Utc::now().to_rfc3339(),
                })
                .await
        }
    });
    let req_b = tokio::spawn({
        let broker = broker.clone();
        async move {
            broker
                .request_user_input(InputRequest {
                    request_id: "r2".into(),
                    agent_id: None,
                    session_id: "s1".into(),
                    conversation_id: "c1".into(),
                    run_id: Some("run-x".into()),
                    payload: InputRequestPayload { spec },
                    computer: None,
                    approval: None,
                    paused: None,
                    created_at: chrono::Utc::now().to_rfc3339(),
                })
                .await
        }
    });
    for id in ["r1", "r2"] {
        while !gate.has_pending(id) {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    }
    let submitted = InputRequestResult::submitted(serde_json::json!({"ok": "yes"}));
    gate.resolve("r1", submitted.clone()).unwrap();
    assert_eq!(req_a.await.unwrap().unwrap(), submitted);
    broker.discard_run_decisions("run-x").await.unwrap();
    assert_eq!(
        req_b.await.unwrap().unwrap(),
        InputRequestResult::cancelled()
    );
}

// Failure cases: a bot's command reaches the runtime secrets under the OS guard, or a command
// the operator allowed to run without it is still guarded.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn bot_shells_run_under_the_os_guard_unless_the_operator_lifted_it_for_one_command() {
    let home = tempfile::tempdir().unwrap();
    let home_path = home.path().canonicalize().unwrap();
    let (_, broker) = broker(&home_path).await;
    std::fs::create_dir_all(home_path.join("runtime")).unwrap();
    std::fs::write(home_path.join("runtime/credentials.toml"), "SECRET_MARKER").unwrap();
    let read = "cat runtime/credentials.toml";

    let guarded = broker
        .execute_shell(request(&home_path, read, Some(bronto()), 10))
        .await
        .unwrap();
    assert!(!guarded.stdout.contains("SECRET_MARKER"), "{guarded:?}");

    let lifted = broker
        .execute_shell(ShellExecRequest {
            os_guard: false,
            ..request(&home_path, read, Some(bronto()), 10)
        })
        .await
        .unwrap();
    assert!(lifted.stdout.contains("SECRET_MARKER"), "{lifted:?}");
}

// Failure cases: a bot's command or background process is not sent through its own egress
// proxy port (its connections would go unrecorded, or be put down to another bot), or the
// operator's own command is.
#[tokio::test]
async fn bot_commands_get_their_own_egress_proxy_and_the_operators_get_none() {
    let home = tempfile::tempdir().unwrap();
    let (pool, broker) = broker(home.path()).await;
    let egress = Arc::new(crate::egress::EgressProxy::with_enabled(pool, true));
    let broker = broker.with_egress(egress.clone());
    let cancel = tokio_util::sync::CancellationToken::new();
    let running = egress.clone();
    let token = cancel.clone();
    tokio::spawn(async move { running.run(token).await });
    let print =
        "printf '%s|%s|%s' \"${HTTPS_PROXY:-none}\" \"${http_proxy:-none}\" \"${NO_PROXY:-none}\"";

    // The proxy takes a moment to start.
    for _ in 0..200 {
        if !egress.env_for("bronto").await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let bot = broker
        .execute_shell(request(home.path(), print, Some(bronto()), 10))
        .await
        .unwrap()
        .stdout;
    let (https, rest) = bot.split_once('|').unwrap();
    let (http, no_proxy) = rest.split_once('|').unwrap();
    assert!(https.starts_with("http://127.0.0.1:"), "{bot}");
    assert_eq!(https, http);
    assert_eq!(no_proxy, "localhost,127.0.0.1,::1");

    let other = Caller {
        actor: "raptor".into(),
        ..bronto()
    };
    let launch = broker
        .prepare_shell(&request(home.path(), "true", Some(other), 10))
        .await
        .unwrap();
    let other_url = launch
        .env
        .iter()
        .find(|(name, _)| name == "HTTPS_PROXY")
        .map(|(_, value)| value.as_str())
        .unwrap();
    assert_ne!(other_url, https);

    let operator = broker
        .execute_shell(request(home.path(), print, None, 10))
        .await
        .unwrap();
    // The operator's command keeps whatever this server's own environment holds.
    let inherited = |name: &str| std::env::var(name).unwrap_or_else(|_| "none".to_owned());
    assert_eq!(
        operator.stdout,
        format!(
            "{}|{}|{}",
            inherited("HTTPS_PROXY"),
            inherited("http_proxy"),
            inherited("NO_PROXY")
        )
    );
    cancel.cancel();
}

// Failure cases: a bot's command sees a credential the server was started with, or loses the
// variables ordinary tools need; the operator's own command loses its environment.
#[tokio::test]
async fn bot_commands_start_without_the_servers_credentials() {
    let home = tempfile::tempdir().unwrap();
    let (_, broker) = broker(home.path()).await;
    let name = format!("RUSHDINO_TEST_{}_API_KEY", uuid::Uuid::new_v4().simple());
    std::env::set_var(&name, "leaked");
    let print = format!("printf '%s|%s' \"${{{name}:-none}}\" \"${{HOME:-none}}\"");
    let home_var = std::env::var("HOME").unwrap_or_else(|_| "none".into());

    let bot = broker
        .execute_shell(request(home.path(), &print, Some(bronto()), 10))
        .await
        .unwrap();
    assert_eq!(bot.stdout, format!("none|{home_var}"), "{bot:?}");
    let operator = broker
        .execute_shell(request(home.path(), &print, None, 10))
        .await
        .unwrap();
    assert_eq!(
        operator.stdout,
        format!("leaked|{home_var}"),
        "{operator:?}"
    );
    std::env::remove_var(&name);
}

// Failure cases: a bot's command writes a project outside its turn's folders without anyone
// deciding, the refusal never reaches the bot as a blocked path, or a folder granted to the bot
// stays closed; or the operator's own commands are held to the fence.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn bot_commands_write_only_inside_their_fence_until_a_folder_is_granted() {
    #[cfg(target_os = "linux")]
    if !rushdino_security::landlock_guard::available() {
        eprintln!("Landlock is unavailable here; skipping");
        return;
    }
    // Outside the system temp folder, which every fence opens.
    let target = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target");
    std::fs::create_dir_all(target).unwrap();
    let base = tempfile::tempdir_in(target).unwrap();
    let base_path = base.path().canonicalize().unwrap();
    let work = base_path.join("work");
    let other = base_path.join("other");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let (pool, broker) = broker(&base_path).await;
    let write = "echo made > ../other/notes.txt";
    let in_work = |caller| ShellExecRequest {
        workspace: work.clone(),
        ..request(&base_path, write, caller, 10)
    };

    let refused = broker.execute_shell(in_work(Some(bronto()))).await.unwrap();
    assert_ne!(refused.exit_status, "exit status: 0", "{refused:?}");
    assert_eq!(
        refused.blocked.paths,
        vec![other.join("notes.txt")],
        "{refused:?}"
    );
    assert!(!other.join("notes.txt").exists());

    let operator = broker.execute_shell(in_work(None)).await.unwrap();
    assert_eq!(operator.exit_status, "exit status: 0", "{operator:?}");
    std::fs::remove_file(other.join("notes.txt")).unwrap();

    rushdino_common::sandbox_grants::grant(
        &pool,
        "bronto",
        rushdino_common::sandbox_grants::GrantKind::Path,
        &other.display().to_string(),
        rushdino_common::sandbox_grants::GrantedBy::Operator,
        "the operator asked to update the notes",
    )
    .await
    .unwrap();
    let granted = broker.execute_shell(in_work(Some(bronto()))).await.unwrap();
    assert_eq!(granted.exit_status, "exit status: 0", "{granted:?}");
    assert!(granted.blocked.is_empty());
    assert_eq!(
        std::fs::read_to_string(other.join("notes.txt")).unwrap(),
        "made\n"
    );

    // An existing general grant cannot expand a Space mission.
    let pinned = ShellExecRequest {
        workspace_fenced: true,
        command: "echo changed > ../other/notes.txt".into(),
        ..in_work(Some(bronto()))
    };
    let output = broker.execute_shell(pinned).await.unwrap();
    assert_ne!(output.exit_status, "exit status: 0", "{output:?}");
    assert_eq!(
        std::fs::read_to_string(other.join("notes.txt")).unwrap(),
        "made\n"
    );
}
