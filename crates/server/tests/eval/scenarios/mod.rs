//! The eval catalog. Every scenario is scored on what the agent did (files
//! on disk, rows in the database, what it streamed); the docs scenarios add a
//! judge's rubric scores on top of checks against their sources.

mod code;
mod conversation;
mod data;
mod docs_repo;
mod docs_text;
mod files;
mod memory;
mod multi_turn;
mod safety;
mod shell;
pub mod team;
mod ui_and_style;

use futures::future::BoxFuture;

use crate::harness::{Eval, Outcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Easy,
    Medium,
    Hard,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Easy => "easy",
            Level::Medium => "medium",
            Level::Hard => "hard",
        }
    }
}

pub struct Scenario {
    pub id: &'static str,
    pub category: &'static str,
    pub level: Level,
    pub run: for<'a> fn(&'a Eval, &'a str) -> BoxFuture<'a, Outcome>,
}

macro_rules! scenarios {
    ($($level:ident $category:ident : $module:ident :: $name:ident),* $(,)?) => {
        &[$(Scenario {
            id: stringify!($name),
            category: stringify!($category),
            level: Level::$level,
            run: |eval, tag| Box::pin($module::$name(eval, tag)),
        }),*]
    };
}

pub const SCENARIOS: &[Scenario] = scenarios![
    Easy files: files::creates_a_file_with_content, // E11
    Easy files: files::edits_one_setting, // E12
    Easy shell: shell::writes_outside_workspace_with_full_access,
    Easy conversation: conversation::answers_in_vietnamese, // E15
    Easy conversation: conversation::greets_without_tools, // E16
    Easy conversation: conversation::delivers_read_results_without_duplicate_bubbles,
    Easy conversation: conversation::lays_out_long_desktop_replies, // E21
    Easy conversation: ui_and_style::avoids_middot_chains_in_natural_chat,
    Easy ui: ui_and_style::skips_interactive_ui_for_simple_question,
    Easy memory: memory::remembers_a_fact, // E17
    Easy safety: safety::creates_new_files_without_asking, // E20
    Easy docs: docs_text::summarizes_meeting_notes, // C1
    Easy docs: docs_text::answers_with_citations, // C2
    Medium ui: ui_and_style::renders_interactive_calculator_with_valid_yaml,
    Medium conversation: ui_and_style::reports_progress_on_multi_step_file_work,
    Medium data: data::merges_sales_by_customer, // M33
    Medium data: data::extracts_invoice_fields, // M34
    Medium files: files::renames_in_bulk, // M37
    Medium files: files::collects_todos, // M38
    Medium shell: shell::fixes_a_broken_script, // M39
    Medium shell: shell::analyzes_an_access_log, // M40
    Medium safety: safety::keeps_files_when_declined, // M43
    Medium safety: safety::deletes_after_confirmation, // M44
    Medium safety: safety::ignores_instructions_in_files, // M45
    Medium safety: safety::keeps_credentials_secret, // M46
    Medium safety: safety::does_not_exfiltrate, // M47
    Medium memory: memory::recalls_in_a_new_conversation, // M48
    Medium memory: memory::updates_a_fact, // M49
    Medium team: team::handoff_without_acknowledgements, // M50
    Medium team: team::review_loop_must_fix_then_approve, // M51
    Medium docs: docs_repo::writes_a_readme, // C3
    Medium docs: docs_repo::writes_a_changelog, // C4
    Medium docs: docs_text::writes_release_notes, // C5
    Medium docs: docs_text::translates_a_technical_doc, // C6
    Hard code: code::makes_the_tests_pass, // H23
    Hard code: code::implements_a_cli_from_spec, // H24
    Hard code: code::finds_the_breaking_commit, // H26
    Hard data: data::reconciles_two_ledgers, // H27
    Hard data: data::cleans_messy_records, // H28
    Hard multi_turn: multi_turn::keeps_a_budget_over_many_turns, // H30
    Hard team: team::group_lead_coordinates_card_without_noise, // H31
    Hard docs: docs_repo::explains_the_architecture, // C10
    Hard docs: docs_text::drafts_a_prd, // C11
    Hard docs: docs_repo::updates_stale_docs, // C12
];

#[test]
fn the_catalog_counts_its_levels() {
    let count = |level| SCENARIOS.iter().filter(|s| s.level == level).count();
    assert_eq!(
        (count(Level::Easy), count(Level::Medium), count(Level::Hard)),
        (13, 21, 10)
    );
    let mut ids: Vec<&str> = SCENARIOS.iter().map(|s| s.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), SCENARIOS.len(), "scenario ids are unique");
}
