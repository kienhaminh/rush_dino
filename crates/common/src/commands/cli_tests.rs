use super::{split_cli_words, RunWaitArgs};

#[test]
fn run_wait_preserves_cli_flags_and_rejects_shell_or_unknown_arguments() {
    let words =
        split_cli_words("rushdino run wait 'run-b' --timeout-ms=37 --finished --json").unwrap();
    let args = RunWaitArgs::parse(&words[3..]).unwrap();
    assert_eq!(args.id, "run-b");
    assert_eq!(args.timeout_ms, 37);
    assert!(args.finished && args.json);
    let defaults = RunWaitArgs::parse(&["run-b".into()]).unwrap();
    assert_eq!(defaults.timeout_ms, 25_000);
    assert!(!defaults.finished && !defaults.json);
    for command in [
        "run-b --unknown",
        "run-b --timeout-ms=-1",
        "run-b --timeout-ms",
        "run-b extra",
    ] {
        assert!(
            RunWaitArgs::parse(&split_cli_words(command).unwrap()).is_err(),
            "{command}"
        );
    }
    for command in [
        "rushdino run wait $(printf run-b)",
        "rushdino run wait run-b; touch effect",
        "rushdino run wait run-b > output",
    ] {
        assert!(split_cli_words(command).is_none(), "{command}");
    }
}
