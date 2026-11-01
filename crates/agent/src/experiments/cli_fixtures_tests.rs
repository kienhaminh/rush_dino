use serde_json::json;

use super::{direct_invocation, record, reply, CliFixture, CliMatch, TrialCli, NO_FIXTURE_EXIT};

fn fixture(value: serde_json::Value) -> CliFixture {
    serde_json::from_value(value).expect("valid fixture")
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

#[test]
fn exact_prefix_and_args_compare_words_differently() {
    let exact =
        fixture(json!({"command": "rushdino project spec list --project p1", "match": "exact"}));
    let prefix = fixture(json!({"command": "rushdino project spec", "match": "prefix"}));
    let args = fixture(json!({"command": "rushdino project spec get login"}));
    assert_eq!(args.mode, CliMatch::Args);

    let list = argv(&["project", "spec", "list", "--project", "p1"]);
    assert!(exact.matches(&list));
    assert!(exact.matches(&argv(&["project", "spec", "list", "--project=p1"])));
    assert!(!exact.matches(&argv(&[
        "project",
        "spec",
        "list",
        "--project",
        "p1",
        "--json"
    ])));

    assert!(prefix.matches(&list));
    assert!(!prefix.matches(&argv(&["knowledge", "search", "project", "spec"])));

    let get = argv(&[
        "project",
        "spec",
        "get",
        "--project",
        "p1",
        "login",
        "--json",
    ]);
    assert!(args.matches(&get));
    assert!(!args.matches(&argv(&[
        "project",
        "spec",
        "get",
        "--project",
        "p1",
        "exports"
    ])));
    assert!(
        !args.matches(&argv(&["project", "spec", "login", "get"])),
        "order counts"
    );
}

#[test]
fn the_first_matching_fixture_answers_with_its_output_and_exit_code() {
    let fixtures = vec![
        fixture(
            json!({"command": "rushdino project spec submit", "stderr": "draft has an unchecked open question", "exitCode": 4}),
        ),
        fixture(json!({"command": "rushdino project spec get", "stdout": {"slug": "login"}})),
        fixture(
            json!({"command": "rushdino project spec", "match": "prefix", "stdout": "fallback"}),
        ),
    ];
    let (answer, call) = reply(
        &fixtures,
        &[],
        &argv(&["project", "spec", "get", "login", "--json"]),
    );
    assert_eq!(answer.stdout, "{\"slug\":\"login\"}\n");
    assert_eq!(answer.exit_code, 0);
    assert_eq!(call.fixture, Some(1));
    assert_eq!(call.command, "rushdino project spec get login --json");

    let (answer, call) = reply(
        &fixtures,
        &[],
        &argv(&["project", "spec", "submit", "--project", "p1", "login"]),
    );
    assert_eq!((answer.stdout.as_str(), answer.exit_code), ("", 4));
    assert_eq!(answer.stderr, "draft has an unchecked open question");
    assert_eq!(call.exit_code, 4);

    let (answer, call) = reply(&fixtures, &[], &argv(&["project", "spec", "list"]));
    assert_eq!(answer.stdout, "fallback\n");
    assert_eq!(call.fixture, Some(2));
}

#[test]
fn an_unmatched_call_fails_closed_and_is_recorded_as_a_miss() {
    let fixtures = vec![fixture(
        json!({"command": "rushdino knowledge search", "stdout": "hit"}),
    )];
    let (answer, call) = reply(
        &fixtures,
        &[],
        &argv(&["project", "spec", "draft", "--title", "Two words"]),
    );
    assert_eq!(answer.exit_code, NO_FIXTURE_EXIT);
    assert!(answer.stdout.is_empty());
    assert!(
        answer.stderr.contains("no CLI fixture of this Trial matches `rushdino project spec draft --title 'Two words'`"),
        "{}",
        answer.stderr
    );
    assert!(answer.stderr.contains("never reaches the RushDino server"));
    assert_eq!(call.fixture, None);
    assert_eq!(call.exit_code, NO_FIXTURE_EXIT);
    let (_, none) = reply(&[], &[], &argv(&["status"]));
    assert_eq!(none.fixture, None);
}

#[test]
fn a_fixture_with_times_answers_that_many_calls_then_falls_through() {
    let fixtures = vec![
        fixture(
            json!({"command": "rushdino workflow create", "stderr": "spec_cover_invalid: login AC-3 covered by no node", "exitCode": 1, "times": 1}),
        ),
        fixture(json!({"command": "rushdino workflow create", "stdout": {"id": "wf_1"}})),
    ];
    let create = argv(&["workflow", "create", "--file", "wf.json"]);
    let (first, call) = reply(&fixtures, &[], &create);
    assert_eq!(first.exit_code, 1);
    let (second, again) = reply(&fixtures, &[call], &create);
    assert_eq!((second.exit_code, again.fixture), (0, Some(1)));
    assert!(serde_json::from_value::<CliFixture>(
        json!({"command": "rushdino status", "times": 0})
    )
    .is_err());
}

#[test]
fn expected_fixtures_no_call_matched_are_missed() {
    let fixtures = vec![
        fixture(json!({"command": "rushdino knowledge search", "expect": true})),
        fixture(json!({"command": "rushdino project spec draft", "expect": true})),
        fixture(json!({"command": "rushdino session search"})),
    ];
    let (_, call) = reply(
        &fixtures,
        &[],
        &argv(&["knowledge", "search", "login", "--json"]),
    );
    let recorded = record(&fixtures, vec![call.clone()]);
    assert_eq!(recorded.calls, vec![call]);
    assert_eq!(
        recorded.missed,
        vec!["rushdino project spec draft".to_owned()]
    );
}

#[test]
fn fixtures_are_validated_and_round_trip_minimally() {
    for bad in [
        json!({"command": "rushdino"}),
        json!({"command": "git status"}),
        json!({"command": "rushdino project spec list | jq ."}),
        json!({"command": "rushdino status", "exitCode": 300}),
        json!({"command": "rushdino status", "match": "regex"}),
        json!({"command": "rushdino status", "output": "x"}),
    ] {
        assert!(
            serde_json::from_value::<CliFixture>(bad.clone()).is_err(),
            "{bad}"
        );
    }
    let raw = json!({"command": "rushdino status --json", "stdout": {"ok": true}});
    assert_eq!(serde_json::to_value(fixture(raw.clone())).unwrap(), raw);
    let full = json!({"command": "rushdino status", "match": "exact", "stdout": "up", "stderr": "warn", "exitCode": 2, "expect": true});
    assert_eq!(serde_json::to_value(fixture(full.clone())).unwrap(), full);
}

#[test]
fn only_a_plain_rushdino_call_is_a_direct_invocation() {
    assert_eq!(
        direct_invocation(r#"rushdino knowledge search "login flow" --json"#),
        Some(argv(&["knowledge", "search", "login flow", "--json"]))
    );
    assert_eq!(
        direct_invocation("/usr/local/bin/rushdino project spec get 'it''s' --json"),
        Some(argv(&["project", "spec", "get", "its", "--json"]))
    );
    for compound in [
        "rushdino project spec list --json | jq .",
        "rushdino status && rm -rf x",
        "rushdino knowledge search \"$(cat q)\"",
        "FOO=1 rushdino status",
        "rushdino status > out.json",
        "echo rushdino status",
        "rushdinox status",
        "rushdino 'unterminated",
    ] {
        assert_eq!(direct_invocation(compound), None, "{compound}");
    }
}

#[test]
fn a_trial_cli_answers_records_and_reports_its_calls() {
    let home = tempfile::tempdir().unwrap();
    let fixtures = vec![fixture(
        json!({"command": "rushdino project spec get", "stdout": {"slug": "login"}, "expect": true}),
    )];
    let cli = TrialCli::prepare(home.path(), &fixtures, None).unwrap();
    assert_eq!(cli.dir(), TrialCli::dir_in(home.path()));
    assert!(cli.bin_dir().join("rushdino").is_file());
    assert_eq!(
        cli.record().unwrap().missed,
        vec!["rushdino project spec get".to_owned()]
    );

    let hit = cli.answer(&argv(&["project", "spec", "get", "login"]));
    assert_eq!(hit.stdout, "{\"slug\":\"login\"}\n");
    let miss = TrialCli::open(cli.dir()).answer(&argv(&["project", "spec", "draft"]));
    assert_eq!(miss.exit_code, NO_FIXTURE_EXIT);

    let recorded = cli.record().unwrap();
    assert!(recorded.missed.is_empty());
    let fixtures: Vec<_> = recorded.calls.iter().map(|c| c.fixture).collect();
    assert_eq!(fixtures, vec![Some(0), None]);

    let broken = TrialCli::open(&home.path().join("absent"));
    let answer = broken.answer(&argv(&["status"]));
    assert_eq!(answer.exit_code, NO_FIXTURE_EXIT);
    assert!(answer.stderr.contains("unreadable"), "{}", answer.stderr);
}

#[cfg(unix)]
#[test]
fn the_refusing_shim_fails_every_call() {
    let home = tempfile::tempdir().unwrap();
    let cli = TrialCli::prepare(home.path(), &[], None).unwrap();
    let out = std::process::Command::new(cli.bin_dir().join("rushdino"))
        .args(["project", "spec", "list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("never reaches the RushDino server"));
}
