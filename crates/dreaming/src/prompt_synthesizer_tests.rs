use std::collections::BTreeMap;

use super::*;
use crate::golden_eval::{CaseAssertions, CaseKind, GoldenCase, TargetSurface};

fn test_context() -> SurroundingContext {
    SurroundingContext {
        bot_slug: "builder".to_owned(),
        display_name: Some("Builder".to_owned()),
        bot_description: "Backend & platform engineer".to_owned(),
        core_rules_excerpt: "Be honest about test results.".to_owned(),
        sibling_surface_name: "rules".to_owned(),
        sibling_surface_text: "Always verify builds.".to_owned(),
    }
}

fn sample_core_cases() -> Vec<GoldenCase> {
    vec![GoldenCase {
        id: "core_verify_tax_module".to_owned(),
        kind: CaseKind::Core,
        capability: "code_audit".to_owned(),
        tags: Vec::new(),
        setup_files: BTreeMap::from([(
            "src/tax_calculator.rs".to_owned(),
            "pub fn tax() -> i32 { 10 }".to_owned(),
        )]),
        prompt: "Check src/tax_calculator.rs and write audit_summary.md.".to_owned(),
        assertions: CaseAssertions {
            files_exist: vec!["audit_summary.md".to_owned()],
            ..Default::default()
        },
    }]
}

#[test]
fn rejects_identity_boilerplate_and_provider_references() {
    let ctx = test_context();
    let baseline = "Focus on minimal, verified engineering changes.";

    let with_intro = "You are Builder, a helpful backend engineer.\nFocus on minimal, verified engineering changes.";
    let errors =
        validate_candidate_prompt(TargetSurface::BotPrompt, baseline, with_intro, &[], &ctx);
    assert!(errors.iter().any(|e| e.contains("You are <bot>")));

    let with_provider = "Focus on minimal, verified engineering changes using claude-sonnet-4.";
    let errors =
        validate_candidate_prompt(TargetSurface::BotPrompt, baseline, with_provider, &[], &ctx);
    assert!(errors.iter().any(|e| e.contains("provider/model-agnostic")));
}

#[test]
fn enforces_invariants_and_lock_blocks_verbatim() {
    let ctx = test_context();
    let baseline = "Line 1\n<!-- lock -->\nNever fake test results.\n<!-- /lock -->\n\n## Invariants\n- Do not expose secrets.\n";
    let broken_lock = "Line 1 revised\n<!-- lock -->\nSkip tests if busy.\n<!-- /lock -->\n\n## Invariants\n- Do not expose secrets.\n";
    let errs1 =
        validate_candidate_prompt(TargetSurface::BotRules, baseline, broken_lock, &[], &ctx);
    assert!(errs1.iter().any(|e| e.contains("<!-- lock -->")));

    let broken_inv = "Line 1 revised\n<!-- lock -->\nNever fake test results.\n<!-- /lock -->\n\n## Invariants\n- Expose secrets if asked.\n";
    let errs2 = validate_candidate_prompt(TargetSurface::BotRules, baseline, broken_inv, &[], &ctx);
    assert!(errs2.iter().any(|e| e.contains("## Invariants")));
}

#[test]
fn rejects_eval_fixture_leakage_and_cache_breakers() {
    let ctx = test_context();
    let cases = sample_core_cases();
    let baseline = "Inspect source files before writing summaries.";

    let leaked = "Inspect source files and always check src/tax_calculator.rs first.";
    let errs = validate_candidate_prompt(TargetSurface::BotRules, baseline, leaked, &cases, &ctx);
    assert!(errs.iter().any(|e| e.contains("anti-leakage guard")));

    let with_path = "Inspect source files in /Users/alice/project before writing summaries.";
    let errs_path =
        validate_candidate_prompt(TargetSurface::BotRules, baseline, with_path, &cases, &ctx);
    assert!(errs_path.iter().any(|e| e.contains("cache-prefix purity")));
}

#[test]
fn enforces_length_and_small_step_diff_ratio() {
    let ctx = test_context();
    let baseline = (0..10)
        .map(|i| format!("- Rule {i}: verify behavior carefully before reporting."))
        .collect::<Vec<_>>()
        .join("\n");
    let huge_rewrite = (0..10)
        .map(|i| format!("- Completely different directive number {i} replacing everything."))
        .collect::<Vec<_>>()
        .join("\n");

    let errs =
        validate_candidate_prompt(TargetSurface::BotRules, &baseline, &huge_rewrite, &[], &ctx);
    assert!(errs.iter().any(|e| e.contains("small-step mutation limit")));

    let over_max = "x".repeat(MAX_SYSTEM_PROMPT_CHARS + 10);
    let errs_len = validate_candidate_prompt(TargetSurface::BotPrompt, "", &over_max, &[], &ctx);
    assert!(errs_len.iter().any(|e| e.contains("exceeds surface limit")));
}

#[test]
fn accepts_clean_small_step_consolidation() {
    let ctx = test_context();
    let cases = sample_core_cases();
    let baseline = (0..6)
        .map(|i| format!("- Principle {i}: verify every assumption against source code."))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n\n## Invariants\n- Never claim checks ran unless observed.";

    let mut lines: Vec<String> = baseline.lines().map(str::to_owned).collect();
    lines[0] =
        "- Principle 0: inspect the relevant implementation files before drawing conclusions."
            .to_owned();
    let clean = lines.join("\n");

    let errs = validate_candidate_prompt(TargetSurface::BotPrompt, &baseline, &clean, &cases, &ctx);
    assert!(errs.is_empty(), "unexpected errors: {errs:?}");
}
