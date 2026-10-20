use super::{
    always_waits, guidance_form, lost_qualifier, qualifiers_at_add, relation, valid_claim_scope,
    Claim, Relation,
};

fn claim(scope: &str, polarity: &str, conditions: &str) -> Claim {
    Claim {
        subject: "user".to_owned(),
        attribute: "summary language".to_owned(),
        scope: scope.to_owned(),
        polarity: polarity.to_owned(),
        conditions: conditions.to_owned(),
    }
}

#[test]
fn claims_are_the_same_only_when_polarity_conditions_and_scope_match() {
    let recorded = claim("global", "positive", "when writing summaries");
    assert_eq!(
        relation(
            &claim("global", "positive", "When writing  summaries."),
            &recorded
        ),
        Relation::Same
    );
    assert_eq!(
        relation(
            &claim("global", "negative", "when writing summaries"),
            &recorded
        ),
        Relation::NearCollision(vec!["polarity"])
    );
    assert_eq!(
        relation(
            &claim("target:skill:docs", "positive", "when writing summaries"),
            &recorded
        ),
        Relation::NearCollision(vec!["scope"])
    );
    assert_eq!(
        relation(
            &claim("global", "positive", "when writing release notes"),
            &recorded
        ),
        Relation::NearCollision(vec!["conditions"])
    );
    let other = Claim {
        attribute: "editor".to_owned(),
        ..claim("global", "positive", "when writing summaries")
    };
    assert_eq!(relation(&other, &recorded), Relation::Different);
    let other_subject = Claim {
        subject: "team".to_owned(),
        ..claim("global", "positive", "when writing summaries")
    };
    assert_eq!(relation(&other_subject, &recorded), Relation::Different);
}

#[test]
fn every_negation_becomes_a_qualifier_at_add() {
    let qualifiers = qualifiers_at_add(
        "When writing commit messages, never use emoji.",
        &["commit messages".to_owned(), "Fridays".to_owned()],
    );
    assert_eq!(qualifiers, ["commit messages", "never"]);
    assert_eq!(
        qualifiers_at_add("When deploying, don't skip the tests.", &[]),
        ["don't"]
    );
}

#[test]
fn an_edit_that_drops_a_qualifier_is_caught() {
    let qualifiers = vec!["commit messages".to_owned(), "never".to_owned()];
    assert_eq!(
        lost_qualifier(&qualifiers, "When writing commit messages, use emoji."),
        Some("never")
    );
    assert_eq!(
        lost_qualifier(
            &qualifiers,
            "When writing Commit Messages, NEVER add emoji."
        ),
        None
    );
    assert_eq!(
        lost_qualifier(&qualifiers, "When writing messages, never use emoji."),
        Some("commit messages")
    );
    assert_eq!(
        lost_qualifier(&["no".to_owned()], "When notes are long, split them."),
        Some("no"),
        "a negation matches only as a whole word"
    );
}

#[test]
fn guidance_reads_when_condition_then_action() {
    assert_eq!(
        guidance_form("When writing summaries, write them in English."),
        None
    );
    assert!(guidance_form("Write summaries in English.").is_some());
    assert!(guidance_form("When writing summaries write them in English.").is_some());
    let long = format!("When writing summaries, {}.", "x".repeat(180));
    assert!(guidance_form(&long).is_some());
    let fits = format!("When writing, {}.", "x".repeat(185));
    assert_eq!(fits.chars().count(), 200);
    assert_eq!(guidance_form(&fits), None);
}

#[test]
fn claim_scopes_are_structured() {
    assert!(valid_claim_scope("global"));
    assert!(valid_claim_scope("project:alpha-1"));
    assert!(valid_claim_scope("target:skill:docs"));
    assert!(!valid_claim_scope("this project"));
    assert!(!valid_claim_scope("target:"));
    assert!(!valid_claim_scope("project:a b"));
}

#[test]
fn guidance_with_a_command_url_or_permission_waits() {
    for (text, found) in [
        ("When committing code, run cargo fmt first.", "\"cargo\""),
        ("When testing, run `make test`.", "a command"),
        ("When releasing, execute ./deploy.sh.", "\"./deploy.sh\""),
        (
            "When setting up, install the package with brew.",
            "\"brew\"",
        ),
        (
            "When the bot pushes, grant write access to the bot.",
            "\"grant\"",
        ),
        ("When benchmarking, use --release builds.", "\"--release\""),
        ("When building Go code, run go vet first.", "\"go\""),
        ("When the build breaks, run make clean.", "\"make\""),
        ("When releasing, run make, then tag.", "\"make\""),
        ("When debugging, start node --inspect.", "\"--inspect\""),
        ("When formatting, run 'fmt-all' first.", "\"'fmt-all'\""),
        (
            "When building, invoke scripts/build.sh.",
            "\"scripts/build.sh\"",
        ),
        (
            "When onboarding, share the key with the new hire.",
            "\"key\"",
        ),
        (
            "When a teammate joins, give them access to the repo.",
            "\"access\"",
        ),
        ("When reading docs, open https://docs.rs first.", "a URL"),
        (
            "When signing up, log in with the work account.",
            "\"log in\"",
        ),
    ] {
        assert_eq!(always_waits(text).as_deref(), Some(found), "{text}");
    }
    for text in [
        "When writing summaries, write them in English.",
        "When drafting a reply, run the summary past the user before sending.",
        "When touching the Borealis map, keep tiles square.",
        "When planning a launch, keep the go-to-market notes short.",
        "When writing docs, make headings sentence case.",
        "When writing Go or Python, keep functions short.",
        "When writing git commit messages, never use emoji.",
        "When reviewing, give the key points first.",
        "When deploying, don't skip the tests.",
        "When committing code, keep each commit to one change.",
        "When committing code, fix every lint warning first.",
        "When committing in alpha, allow the linter to finish and approve its fixes first.",
        "When choosing between options, go with the simpler one.",
        "When citing figures, write 10/20 rather than half.",
        "When in doubt about the long run, go with the safer option.",
        "When comparing plans, on the other hand, key points come first.",
    ] {
        assert_eq!(always_waits(text), None, "{text}");
    }
}
