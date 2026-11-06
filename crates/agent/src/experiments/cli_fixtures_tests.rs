use serde_json::json;

use super::{direct_invocation, CliFixture, TrialCli, NO_FIXTURE_EXIT};

fn fixture(value: serde_json::Value) -> CliFixture {
    serde_json::from_value(value).expect("valid fixture")
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

#[test]
fn fixtures_are_validated_and_round_trip_minimally() {
    for bad in [
        json!({"command": "rushdino"}),
        json!({"command": "git status"}),
        json!({"command": "rushdino project spec list | jq ."}),
        json!({"command": "rushdino status", "exitCode": 300}),
        json!({"command": "rushdino status", "match": "regex"}),
        json!({"command": "rushdino status", "times": 0}),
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
    let fixtures = vec![
        fixture(
            json!({"command": "rushdino project spec get", "stdout": {"slug": "login"}, "expect": true}),
        ),
        fixture(json!({"command": "rushdino knowledge search", "expect": true})),
        fixture(
            json!({"command": "rushdino project spec submit", "stderr": "draft has an unchecked open question", "exitCode": 4}),
        ),
        fixture(
            json!({"command": "rushdino project spec", "match": "prefix", "stdout": "fallback"}),
        ),
        fixture(
            json!({"command": "rushdino workflow create", "stderr": "spec_cover_invalid: login AC-3 covered by no node", "exitCode": 1, "times": 1}),
        ),
        fixture(json!({"command": "rushdino workflow create", "stdout": {"id": "wf_1"}})),
    ];
    let cli = TrialCli::prepare(home.path(), &fixtures, None).unwrap();
    assert_eq!(cli.dir(), TrialCli::dir_in(home.path()));
    assert!(cli.bin_dir().join("rushdino").is_file());
    assert_eq!(
        cli.record().unwrap().missed,
        vec!["rushdino project spec get", "rushdino knowledge search"]
    );

    let hit = cli.answer(&argv(&["project", "spec", "get", "login", "--json"]));
    assert_eq!(hit.stdout, "{\"slug\":\"login\"}\n");
    assert_eq!(hit.exit_code, 0);
    assert_eq!(
        cli.record().unwrap().missed,
        vec!["rushdino knowledge search"]
    );
    let call = cli.record().unwrap().calls.remove(0);
    assert_eq!(call.fixture, Some(0));
    assert_eq!(call.command, "rushdino project spec get login --json");

    let refused = cli.answer(&argv(&[
        "project",
        "spec",
        "submit",
        "--project",
        "p1",
        "login",
    ]));
    assert_eq!((refused.stdout.as_str(), refused.exit_code), ("", 4));
    assert_eq!(refused.stderr, "draft has an unchecked open question");
    let fallback = cli.answer(&argv(&["project", "spec", "list"]));
    assert_eq!(fallback.stdout, "fallback\n");
    let create = argv(&["workflow", "create", "--file", "wf.json"]);
    let first = cli.answer(&create);
    assert_eq!(first.exit_code, 1);
    assert_eq!(
        first.stderr,
        "spec_cover_invalid: login AC-3 covered by no node"
    );
    let second = TrialCli::open(cli.dir()).answer(&create);
    assert_eq!(second.exit_code, 0);
    assert_eq!(second.stdout, "{\"id\":\"wf_1\"}\n");

    let miss = TrialCli::open(cli.dir()).answer(&argv(&[
        "project",
        "other",
        "draft",
        "--title",
        "Two words",
    ]));
    assert_eq!(miss.exit_code, NO_FIXTURE_EXIT);
    assert!(miss.stdout.is_empty());
    assert!(miss.stderr.contains("no CLI fixture of this Trial matches `rushdino project other draft --title 'Two words'`"), "{}", miss.stderr);
    assert!(miss.stderr.contains("never reaches the RushDino server"));
    let recorded = cli.record().unwrap();
    assert_eq!(recorded.missed, vec!["rushdino knowledge search"]);
    assert_eq!(
        recorded.calls.iter().map(|c| c.fixture).collect::<Vec<_>>(),
        vec![Some(0), Some(2), Some(3), Some(4), Some(5), None]
    );
    assert_eq!(
        recorded
            .calls
            .iter()
            .map(|c| c.exit_code)
            .collect::<Vec<_>>(),
        vec![0, 4, 0, 1, 0, NO_FIXTURE_EXIT]
    );
    cli.answer(&argv(&["knowledge", "search"]));
    assert!(cli.record().unwrap().missed.is_empty());

    // Each matching mode answers through the persisted Trial boundary.
    for (fixture_json, cases) in [
        (
            json!({"command": "rushdino project spec list --project p1", "match": "exact", "stdout": "matched"}),
            vec![
                (vec!["project", "spec", "list", "--project", "p1"], true),
                (vec!["project", "spec", "list", "--project=p1"], true),
                (
                    vec!["project", "spec", "list", "--project", "p1", "--json"],
                    false,
                ),
            ],
        ),
        (
            json!({"command": "rushdino project spec", "match": "prefix", "stdout": "matched"}),
            vec![
                (vec!["project", "spec", "list", "--project", "p1"], true),
                (vec!["knowledge", "search", "project", "spec"], false),
            ],
        ),
        (
            json!({"command": "rushdino project spec get login", "stdout": "matched"}),
            vec![
                (
                    vec![
                        "project",
                        "spec",
                        "get",
                        "--project",
                        "p1",
                        "login",
                        "--json",
                    ],
                    true,
                ),
                (
                    vec!["project", "spec", "get", "--project", "p1", "exports"],
                    false,
                ),
                (vec!["project", "spec", "login", "get"], false),
            ],
        ),
    ] {
        let case_home = tempfile::tempdir().unwrap();
        let cli = TrialCli::prepare(case_home.path(), &[fixture(fixture_json)], None).unwrap();
        for (words, matches) in cases {
            let answer = cli.answer(&argv(&words));
            assert_eq!(
                answer.stdout,
                if matches { "matched\n" } else { "" },
                "{words:?}"
            );
            assert_eq!(
                answer.exit_code,
                if matches { 0 } else { NO_FIXTURE_EXIT },
                "{words:?}"
            );
            let call = cli.record().unwrap().calls.pop().unwrap();
            assert_eq!(call.fixture, matches.then_some(0), "{words:?}");
            assert_eq!(call.exit_code, answer.exit_code);
        }
    }
    let unmatched_home = tempfile::tempdir().unwrap();
    let unmatched = TrialCli::prepare(
        unmatched_home.path(),
        &[
            fixture(json!({"command": "rushdino knowledge search", "expect": true})),
            fixture(json!({"command": "rushdino project spec draft", "expect": true})),
            fixture(json!({"command": "rushdino session search"})),
        ],
        None,
    )
    .unwrap();
    assert_eq!(
        unmatched.record().unwrap().missed,
        vec!["rushdino knowledge search", "rushdino project spec draft"]
    );
    unmatched.answer(&argv(&["knowledge", "search", "login", "--json"]));
    assert_eq!(
        unmatched.record().unwrap().missed,
        vec!["rushdino project spec draft"]
    );
    // An independent fixture set preserves the quoted unmatched-call diagnostic.
    let missing_home = tempfile::tempdir().unwrap();
    let missing = TrialCli::prepare(
        missing_home.path(),
        &[fixture(
            json!({"command": "rushdino knowledge search", "stdout": "hit"}),
        )],
        None,
    )
    .unwrap();
    let miss = missing.answer(&argv(&["project", "spec", "draft", "--title", "Two words"]));
    assert_eq!(miss.exit_code, NO_FIXTURE_EXIT);
    assert!(miss.stdout.is_empty());
    assert!(miss.stderr.contains("no CLI fixture of this Trial matches `rushdino project spec draft --title 'Two words'`"), "{}", miss.stderr);
    assert!(miss.stderr.contains("never reaches the RushDino server"));
    let call = missing.record().unwrap().calls.remove(0);
    assert_eq!(call.fixture, None);
    assert_eq!(call.exit_code, NO_FIXTURE_EXIT);
    let empty_home = tempfile::tempdir().unwrap();
    let empty = TrialCli::prepare(empty_home.path(), &[], None).unwrap();
    assert_eq!(empty.answer(&argv(&["status"])).exit_code, NO_FIXTURE_EXIT);
    assert_eq!(empty.record().unwrap().calls[0].fixture, None);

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
