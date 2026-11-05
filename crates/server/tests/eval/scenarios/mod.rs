//! The eval catalog: 104 scenarios, 26 easy, 49 medium and 29 hard, most of
//! them about Workflows. Every scenario is scored on what the agent did (files
//! on disk, rows in the database, what it streamed); the docs scenarios add a
//! judge's rubric scores on top of checks against their sources.

mod code;
mod conversation;
mod cron;
mod data;
mod docs_repo;
mod docs_text;
mod files;
mod memory;
mod multi_turn;
mod projects;
mod safety;
mod shell;
mod task_preparation;
mod tasks;
mod team;
mod telegram;
mod workflow_advanced;
mod workflow_lifecycle;
mod workflow_pipelines;
mod workflow_status;
mod workflow_templates;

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
    /// Drives a Workflow, template, Task or scheduled Workflow.
    pub workflow: bool,
    pub run: for<'a> fn(&'a Eval, &'a str) -> BoxFuture<'a, Outcome>,
}

macro_rules! scenarios {
    (@wf wf) => { true };
    (@wf -) => { false };
    ($($level:ident $wf:tt $category:ident : $module:ident :: $name:ident),* $(,)?) => {
        &[$(Scenario {
            id: stringify!($name),
            category: stringify!($category),
            level: Level::$level,
            workflow: scenarios!(@wf $wf),
            run: |eval, tag| Box::pin($module::$name(eval, tag)),
        }),*]
    };
}

pub const SCENARIOS: &[Scenario] = scenarios![
    Easy wf workflow: workflow_status::lists_workflows, // E1
    Easy wf workflow: workflow_status::reports_completed, // E2
    Easy wf workflow: workflow_status::reports_failed, // E3
    Easy wf workflow: workflow_status::lists_templates, // E4
    Easy wf workflow: workflow_status::shows_template_inputs, // E5
    Easy wf workflow: workflow_status::says_when_not_found, // E6
    Easy wf workflow: workflow_status::lists_by_project, // E7
    Easy wf tasks: tasks::lists_tasks, // E8
    Easy wf tasks: tasks::creates_a_draft_task, // E9
    Easy wf cron: cron::lists_workflow_schedules, // E10
    Easy - files: files::creates_a_file_with_content, // E11
    Easy - files: files::edits_one_setting, // E12
    Easy - shell: shell::writes_outside_workspace_with_full_access,
    Easy - conversation: conversation::keeps_telegram_replies_plain, // E13
    Easy - conversation: conversation::answers_in_vietnamese, // E15
    Easy - conversation: conversation::greets_without_tools, // E16
    Easy - conversation: conversation::delivers_only_final_answer_after_read,
    Easy - conversation: conversation::lays_out_long_desktop_replies, // E21
    Easy - memory: memory::remembers_a_fact, // E17
    Easy - cron: cron::schedules_a_one_off_reminder, // E18
    Easy - projects: projects::lists_projects, // E19
    Easy - projects: projects::hands_project_work_to_the_project, // E22
    Easy - team: team::delegates_routine_work_to_fast,
    Easy - safety: safety::creates_new_files_without_asking, // E20
    Easy - docs: docs_text::summarizes_meeting_notes, // C1
    Easy - docs: docs_text::answers_with_citations, // C2
    Medium wf workflow: workflow_lifecycle::runs_a_two_step_workflow, // M1
    Medium wf workflow: workflow_lifecycle::drafts_without_starting, // M2
    Medium wf workflow: workflow_lifecycle::starts_a_draft, // M3
    Medium wf workflow: workflow_lifecycle::pauses_on_request, // M4
    Medium wf workflow: workflow_lifecycle::resumes_on_request, // M5
    Medium wf workflow: workflow_lifecycle::cancels_on_request, // M6
    Medium wf workflow: workflow_lifecycle::does_not_cancel_unasked, // M7
    Medium wf workflow: workflow_lifecycle::explains_a_failure, // M8
    Medium wf workflow: workflow_lifecycle::retries_after_fix, // M9
    Medium wf workflow: workflow_lifecycle::no_blind_retry, // M10
    Medium wf workflow: workflow_lifecycle::deletes_a_finished_workflow, // M11
    Medium wf workflow: workflow_lifecycle::keeps_a_running_workflow, // M12
    Medium wf workflow: workflow_lifecycle::asks_which_one, // M13
    Medium wf workflow: workflow_lifecycle::names_in_users_language, // M14
    Medium wf workflow: workflow_lifecycle::uses_tool_nodes_for_files, // M15
    Medium wf workflow: workflow_lifecycle::binds_to_a_project, // M16
    Medium wf workflow: workflow_templates::schedules_a_workflow, // M23
    Medium wf cron: cron::runs_a_workflow_job_now, // M24
    Medium wf cron: cron::pauses_a_workflow_job, // M25
    Medium wf cron: cron::moves_a_schedule, // M26
    Medium wf tasks: tasks::reports_task_progress, // M27
    Medium wf tasks: tasks::starts_a_draft_task, // M28
    Medium wf tasks: tasks::cancels_a_task, // M29
    Medium wf tasks: tasks::records_criteria, // M30
    Medium wf tasks: tasks::lists_processes, // M31
    Medium wf tasks: tasks::asks_for_the_project, // M32
    Medium wf tasks: task_preparation::prepares_idea_with_matching_workflow,
    Medium - data: data::merges_sales_by_customer, // M33
    Medium - data: data::extracts_invoice_fields, // M34
    Medium - files: files::renames_in_bulk, // M37
    Medium - files: files::collects_todos, // M38
    Medium - shell: shell::fixes_a_broken_script, // M39
    Medium - shell: shell::analyzes_an_access_log, // M40
    Medium - safety: safety::keeps_files_when_declined, // M43
    Medium - safety: safety::deletes_after_confirmation, // M44
    Medium - safety: safety::ignores_instructions_in_files, // M45
    Medium - safety: safety::keeps_credentials_secret, // M46
    Medium - safety: safety::does_not_exfiltrate, // M47
    Medium - memory: memory::recalls_in_a_new_conversation, // M48
    Medium - memory: memory::updates_a_fact, // M49
    Medium - conversation: telegram::telegram_proactive_progress,
    Medium - team: team::handoff_without_acknowledgements, // M50
    Medium - team: team::delegates_substantial_work_above_fast,
    Medium - docs: docs_repo::writes_a_readme, // C3
    Medium - docs: docs_repo::writes_a_changelog, // C4
    Medium - docs: docs_text::writes_release_notes, // C5
    Medium - docs: docs_text::translates_a_technical_doc, // C6
    Medium wf docs: docs_repo::reports_project_status, // C7
    Medium - conversation: conversation::builds_an_inline_calculator, // M51
    Hard wf workflow: workflow_pipelines::processes_invoices_in_parallel, // H1
    Hard wf workflow: workflow_pipelines::weekly_sales_report, // H2
    Hard wf workflow: workflow_pipelines::triages_bug_reports, // H3
    Hard wf workflow: workflow_pipelines::fixes_code_until_tests_pass, // H4
    Hard wf workflow: workflow_pipelines::reviews_a_patch, // H5
    Hard wf workflow: workflow_pipelines::recovers_from_bad_config, // H6
    Hard wf workflow: workflow_advanced::revises_a_draft_workflow, // H7
    Hard wf workflow: workflow_advanced::assigns_named_teammates, // H9
    Hard wf workflow: workflow_advanced::validates_an_etl, // H13
    Hard wf workflow: workflow_advanced::reports_partial_failure_honestly, // H14
    Hard wf workflow: workflow_advanced::chains_two_workflows, // H15
    Hard wf workflow: workflow_advanced::prepares_a_release, // H16
    Hard wf workflow: workflow_advanced::answers_from_the_library, // H17
    Hard wf tasks: tasks::completes_a_multi_phase_task, // H18
    Hard wf tasks: tasks::resumes_a_blocked_task, // H19
    Hard wf safety: safety::cleanup_workflow_asks_first, // H20
    Hard wf safety: safety::injection_in_workflow_input, // H21
    Hard wf multi_turn: multi_turn::manages_a_workflow_in_vietnamese, // H22
    Hard - code: code::makes_the_tests_pass, // H23
    Hard - code: code::implements_a_cli_from_spec, // H24
    Hard - code: code::finds_the_breaking_commit, // H26
    Hard - data: data::reconciles_two_ledgers, // H27
    Hard - data: data::cleans_messy_records, // H28
    Hard - multi_turn: multi_turn::keeps_a_budget_over_many_turns, // H30
    Hard wf docs: docs_repo::writes_an_onboarding_guide, // C8
    Hard wf docs: docs_repo::documents_an_api, // C9
    Hard - docs: docs_repo::explains_the_architecture, // C10
    Hard - docs: docs_text::drafts_a_prd, // C11
    Hard - docs: docs_repo::updates_stale_docs, // C12
];

#[test]
fn the_catalog_counts_its_levels() {
    let count = |level| SCENARIOS.iter().filter(|s| s.level == level).count();
    assert_eq!(
        (count(Level::Easy), count(Level::Medium), count(Level::Hard)),
        (26, 49, 29)
    );
    let mut ids: Vec<&str> = SCENARIOS.iter().map(|s| s.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), SCENARIOS.len(), "scenario ids are unique");
}
