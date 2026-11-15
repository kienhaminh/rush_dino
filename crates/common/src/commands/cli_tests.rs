use super::{cli_request, split_cli_words};

#[test]
fn management_commands_share_json_and_typed_input_without_legacy_flags() {
    use crate::commands::{cli_request, Catalog};
    use serde_json::json;

    let catalog = Catalog::compiled();
    let start = catalog.command("run.start").expect("run.start contract");
    let parse = |id: &str, words: &str| {
        cli_request(
            catalog.command(id).unwrap(),
            &split_cli_words(words).unwrap(),
            |_| panic!("no argument file"),
            Some("managed-intent"),
        )
    };
    let flags = parse(
        "run.start",
        "--message 'Review harness' --skill review --skill coding",
    )
    .unwrap();
    let inline = parse(
        "run.start",
        "--args-json '{\"message\":\"Review harness\",\"skillNames\":[\"review\",\"coding\"]}'",
    )
    .unwrap();
    assert_eq!(flags, inline);
    assert_eq!(
        flags["arguments"]["skillNames"],
        json!(["review", "coding"])
    );
    assert!(!start.help().contains("[--json]"));
    for args in [
        "--message review --json",
        "--message review --args-json '{}'",
        "--message review --project project_demo",
        "--message review --project-id project_demo",
    ] {
        assert!(parse("run.start", args).is_err(), "{args}");
    }
    assert!(parse("run.wait", "--id run_demo --finished").is_err());
    for contract in &catalog.commands {
        assert!(!contract.help().contains("--task-id"), "{}", contract.id);
        assert!(
            parse(&contract.id, "--task-id task_demo").is_err(),
            "{} accepts a retired task binding",
            contract.id
        );
    }
}

#[test]
fn run_wait_preserves_cli_flags_and_rejects_shell_or_unknown_arguments() {
    let catalog = crate::commands::Catalog::compiled();
    let contract = catalog.command("run.wait").unwrap();
    let parse = |text: &str| {
        cli_request(
            contract,
            &split_cli_words(text).unwrap(),
            |_| panic!("no files"),
            Some("wait-request"),
        )
    };
    let args = parse("--id run-b --timeout-ms=37 --until terminal").unwrap();
    assert_eq!(
        args["arguments"],
        serde_json::json!({"id":"run-b","timeoutMs":37,"until":"terminal"})
    );
    let defaults = parse("--id run-b").unwrap();
    assert_eq!(defaults["arguments"]["timeoutMs"], 25_000);
    assert_eq!(defaults["arguments"]["until"], "actionable");
    for command in [
        "--id run-b --unknown",
        "--id run-b --timeout-ms",
        "--id run-b extra",
        "run-b --finished --json",
    ] {
        assert!(parse(command).is_err(), "{command}");
    }
    for command in [
        "rushdino run wait $(printf run-b)",
        "rushdino run wait run-b; touch effect",
        "rushdino run wait run-b > output",
    ] {
        assert!(split_cli_words(command).is_none(), "{command}");
    }
}
