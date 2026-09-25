use clap::Parser;

use super::{Cli, Command, DashboardAction};

#[test]
fn dashboard_issue_code_subcommand_parses() {
    let cli = Cli::try_parse_from(["rushdino", "dashboard", "issue-code"])
        .expect("dashboard issue-code should parse");

    match cli.command {
        Command::Dashboard { action, no_open } => {
            assert!(matches!(action, Some(DashboardAction::IssueCode)));
            assert!(!no_open);
        }
        other => panic!("expected dashboard command, got {other:?}"),
    }
}

#[test]
fn dashboard_no_open_still_parses_without_subcommand() {
    let cli = Cli::try_parse_from(["rushdino", "dashboard", "--no-open"])
        .expect("dashboard --no-open should parse");

    match cli.command {
        Command::Dashboard { action, no_open } => {
            assert!(action.is_none());
            assert!(no_open);
        }
        other => panic!("expected dashboard command, got {other:?}"),
    }
}

#[test]
fn upgrade_subcommand_parses_with_defaults() {
    let cli = Cli::try_parse_from(["rushdino", "upgrade"]).expect("upgrade should parse");

    match cli.command {
        Command::Upgrade { beta, version } => {
            assert!(!beta);
            assert!(version.is_none());
        }
        other => panic!("expected upgrade command, got {other:?}"),
    }
}

#[test]
fn upgrade_subcommand_parses_beta_flag() {
    let cli = Cli::try_parse_from(["rushdino", "upgrade", "--beta"])
        .expect("upgrade --beta should parse");

    match cli.command {
        Command::Upgrade { beta, version } => {
            assert!(beta);
            assert!(version.is_none());
        }
        other => panic!("expected upgrade command, got {other:?}"),
    }
}

#[test]
fn upgrade_subcommand_parses_version_flag() {
    let cli = Cli::try_parse_from(["rushdino", "upgrade", "--version", "1.2.3"])
        .expect("upgrade --version should parse");

    match cli.command {
        Command::Upgrade { beta, version } => {
            assert!(!beta);
            assert_eq!(version.as_deref(), Some("1.2.3"));
        }
        other => panic!("expected upgrade command, got {other:?}"),
    }
}

#[test]
fn downgrade_subcommand_parses_version_flag() {
    let cli = Cli::try_parse_from(["rushdino", "downgrade", "--version", "v1.2.3"])
        .expect("downgrade --version should parse");

    match cli.command {
        Command::Downgrade { version } => assert_eq!(version, "v1.2.3"),
        other => panic!("expected downgrade command, got {other:?}"),
    }
}

#[test]
fn command_variants_parse_for_all_supported_argv() {
    let cases: &[(&str, &[&str], &str)] = &[
        (
            "sessions_list_parses",
            &["rushdino", "sessions", "list"],
            "Sessions",
        ),
        (
            "sessions_list_json_flag_parses",
            &["rushdino", "sessions", "list", "--json"],
            "Sessions",
        ),
        (
            "sessions_create_parses_with_title",
            &["rushdino", "sessions", "create", "--title", "My session"],
            "Sessions",
        ),
        (
            "sessions_message_parses",
            &["rushdino", "sessions", "message", "abc123", "hello"],
            "Sessions",
        ),
        (
            "agents_list_parses",
            &["rushdino", "agents", "list"],
            "Agents",
        ),
        (
            "agents_list_json_flag_parses",
            &["rushdino", "agents", "list", "--json"],
            "Agents",
        ),
        (
            "agents_get_parses",
            &["rushdino", "agents", "get", "agent-123"],
            "Agents",
        ),
        (
            "agents_create_parses",
            &[
                "rushdino",
                "agents",
                "create",
                "--name",
                "csv-wrangler",
                "--description",
                "Cleans local CSVs",
                "--data-capable",
            ],
            "Agents",
        ),
        (
            "agents_assign_parses",
            &[
                "rushdino",
                "agents",
                "assign",
                "data-analyst",
                "--message",
                "Count rows in sales.csv",
            ],
            "Agents",
        ),
        (
            "agents_handoff_parses",
            &[
                "rushdino",
                "agents",
                "handoff",
                "--from",
                "researcher",
                "--to",
                "writer",
                "--message",
                "Draft the notes",
            ],
            "Agents",
        ),
        (
            "workflow_list_parses",
            &["rushdino", "workflow", "list"],
            "Workflow",
        ),
        (
            "workflow_get_parses_with_id",
            &["rushdino", "workflow", "get", "work-abc"],
            "Workflow",
        ),
        (
            "workflow_pause_parses",
            &["rushdino", "workflow", "pause", "work-abc", "--json"],
            "Workflow",
        ),
        (
            "workflow_resume_parses",
            &["rushdino", "workflow", "resume", "work-abc"],
            "Workflow",
        ),
        (
            "workflow_cancel_parses",
            &["rushdino", "workflow", "cancel", "work-abc"],
            "Workflow",
        ),
        (
            "workflow_retry_parses",
            &["rushdino", "workflow", "retry", "work-abc", "--json"],
            "Workflow",
        ),
        (
            "approvals_list_parses",
            &["rushdino", "approvals", "list"],
            "Approvals",
        ),
        (
            "approvals_approve_parses",
            &[
                "rushdino",
                "approvals",
                "approve",
                "req-1",
                "--session",
                "sess-1",
            ],
            "Approvals",
        ),
        (
            "approvals_deny_parses",
            &[
                "rushdino",
                "approvals",
                "deny",
                "req-1",
                "--session",
                "sess-1",
            ],
            "Approvals",
        ),
        (
            "configure_openai_key_parses",
            &["rushdino", "configure", "--openai-key", "sk-test"],
            "Configure",
        ),
        (
            "configure_brave_api_key_parses",
            &["rushdino", "configure", "--brave-api-key", "brave-test"],
            "Configure",
        ),
        (
            "configure_multiple_keys_parses",
            &[
                "rushdino",
                "configure",
                "--openai-key",
                "sk-test",
                "--anthropic-key",
                "ant-test",
            ],
            "Configure",
        ),
        ("doctor_parses", &["rushdino", "doctor"], "Doctor"),
        (
            "doctor_json_flag_parses",
            &["rushdino", "doctor", "--json"],
            "Doctor",
        ),
        (
            "sessions_spawn_parses",
            &[
                "rushdino",
                "sessions",
                "spawn",
                "--agent",
                "agent-123",
                "--prompt",
                "do the thing",
            ],
            "Sessions",
        ),
        (
            "sessions_spawn_json_flag_parses",
            &[
                "rushdino",
                "sessions",
                "spawn",
                "--agent",
                "agent-123",
                "--prompt",
                "do the thing",
                "--json",
            ],
            "Sessions",
        ),
        (
            "sessions_history_parses",
            &["rushdino", "sessions", "history", "sess-abc"],
            "Sessions",
        ),
        (
            "sessions_history_limit_parses",
            &[
                "rushdino", "sessions", "history", "sess-abc", "--limit", "10",
            ],
            "Sessions",
        ),
        (
            "sessions_history_json_flag_parses",
            &["rushdino", "sessions", "history", "sess-abc", "--json"],
            "Sessions",
        ),
        ("cron_list_parses", &["rushdino", "cron", "list"], "Cron"),
        (
            "cron_list_json_parses",
            &["rushdino", "cron", "list", "--json"],
            "Cron",
        ),
        (
            "cron_get_parses",
            &["rushdino", "cron", "get", "job-123"],
            "Cron",
        ),
        (
            "cron_create_parses",
            &[
                "rushdino",
                "cron",
                "create",
                "--schedule",
                "0 * * * *",
                "--prompt",
                "run daily report",
            ],
            "Cron",
        ),
        (
            "cron_create_with_agent_parses",
            &[
                "rushdino",
                "cron",
                "create",
                "--schedule",
                "0 * * * *",
                "--prompt",
                "run daily report",
                "--agent",
                "agent-123",
            ],
            "Cron",
        ),
        (
            "cron_delete_parses",
            &["rushdino", "cron", "delete", "job-123"],
            "Cron",
        ),
        (
            "cron_pause_parses",
            &["rushdino", "cron", "pause", "job-123"],
            "Cron",
        ),
        (
            "cron_resume_parses",
            &["rushdino", "cron", "resume", "job-123"],
            "Cron",
        ),
        (
            "cron_trigger_parses",
            &["rushdino", "cron", "trigger", "job-123"],
            "Cron",
        ),
        (
            "cron_runs_parses",
            &["rushdino", "cron", "runs", "job-123"],
            "Cron",
        ),
        (
            "cron_runs_limit_parses",
            &["rushdino", "cron", "runs", "job-123", "--limit", "5"],
            "Cron",
        ),
        (
            "cron_trigger_json_flag_parses",
            &["rushdino", "cron", "trigger", "job-123", "--json"],
            "Cron",
        ),
        (
            "cron_runs_json_flag_parses",
            &["rushdino", "cron", "runs", "job-123", "--json"],
            "Cron",
        ),
    ];
    for &(name, args, expected) in cases {
        let cli =
            Cli::try_parse_from(args.iter().copied()).unwrap_or_else(|err| panic!("{name}: {err}"));
        let matches_expected = match expected {
            "Sessions" => matches!(&cli.command, Command::Sessions(_)),
            "Agents" => matches!(&cli.command, Command::Agents(_)),
            "Workflow" => matches!(&cli.command, Command::Workflow(_)),
            "Approvals" => matches!(&cli.command, Command::Approvals(_)),
            "Configure" => matches!(&cli.command, Command::Configure(_)),
            "Doctor" => matches!(&cli.command, Command::Doctor(_)),
            "Cron" => matches!(&cli.command, Command::Cron(_)),
            other => panic!("unknown expected command variant: {other}"),
        };
        assert!(
            matches_expected,
            "{name}: unexpected command {:?}",
            cli.command
        );
    }
}

#[test]
fn invalid_command_argv_is_rejected() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "upgrade_subcommand_rejects_beta_and_version_together",
            &["rushdino", "upgrade", "--beta", "--version", "1.2.3"],
            &["--beta", "--version"],
        ),
        (
            "downgrade_subcommand_requires_version_flag",
            &["rushdino", "downgrade"],
            &["--version"],
        ),
        (
            "sessions_create_requires_title",
            &["rushdino", "sessions", "create"],
            &[],
        ),
        (
            "sessions_message_requires_id_and_text",
            &["rushdino", "sessions", "message"],
            &[],
        ),
        (
            "approvals_approve_requires_session",
            &["rushdino", "approvals", "approve", "req-1"],
            &[],
        ),
        (
            "sessions_spawn_requires_agent_and_prompt",
            &["rushdino", "sessions", "spawn"],
            &[],
        ),
        (
            "sessions_history_requires_id",
            &["rushdino", "sessions", "history"],
            &[],
        ),
        ("cron_get_requires_id", &["rushdino", "cron", "get"], &[]),
        (
            "cron_create_requires_schedule_and_prompt",
            &["rushdino", "cron", "create", "--schedule", "0 * * * *"],
            &[],
        ),
        (
            "cron_delete_requires_id",
            &["rushdino", "cron", "delete"],
            &[],
        ),
        ("cron_runs_requires_id", &["rushdino", "cron", "runs"], &[]),
        (
            "cron_create_missing_schedule_fails",
            &["rushdino", "cron", "create", "--prompt", "do something"],
            &[],
        ),
    ];
    for &(name, args, expected_fragments) in cases {
        let err = Cli::try_parse_from(args.iter().copied()).expect_err(name);
        let rendered = err.to_string();
        for fragment in expected_fragments {
            assert!(
                rendered.contains(fragment),
                "{name}: expected {fragment:?} in {rendered:?}"
            );
        }
    }
}

#[test]
fn retired_kanban_command_is_not_registered() {
    assert!(Cli::try_parse_from(["rushdino", "kanban", "board"]).is_err());
}

#[test]
fn retired_workflow_execution_commands_are_not_registered() {
    for command in ["run", "create", "delete", "runs", "run-status"] {
        assert!(
            Cli::try_parse_from(["rushdino", "workflow", command, "work-abc"]).is_err(),
            "legacy workflow command {command} must not be registered"
        );
    }
}
