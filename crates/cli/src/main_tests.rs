use clap::Parser;

use super::Cli;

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
