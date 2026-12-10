use super::{
    guidance_agent_id, guidance_form, guidance_target_supported, lost_qualifier, qualifiers_at_add,
    relation, valid_claim_scope, Claim, Relation,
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
    assert!(valid_claim_scope("target:skill:docs"));
    assert!(!valid_claim_scope("this project"));
    assert!(!valid_claim_scope("target:"));
    assert!(!valid_claim_scope("project:alpha-1"));
}

#[test]
fn guidance_targets_support_main_team_and_valid_peer_agents() {
    assert!(guidance_target_supported(Some("main")));
    assert!(guidance_target_supported(Some("team")));
    assert_eq!(guidance_agent_id(Some("main")), None);

    assert!(guidance_target_supported(Some("agent:writer")));
    assert_eq!(guidance_agent_id(Some("agent:writer")), Some("writer"));
    assert!(guidance_target_supported(Some("agent:code-rev_1")));
    assert_eq!(
        guidance_agent_id(Some("agent:code-rev_1")),
        Some("code-rev_1")
    );

    for rejected in [
        None,
        Some(""),
        Some("agent:"),
        Some("agent:main"),
        Some("agent:bad/id"),
        Some("skill:review"),
        Some("tool:bash"),
        Some("user_preferences"),
    ] {
        assert!(!guidance_target_supported(rejected), "{rejected:?}");
        assert_eq!(guidance_agent_id(rejected), None, "{rejected:?}");
    }
}
