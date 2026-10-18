//! The eval catalog. Every scenario is scored on what the agent did (files on
//! disk, rows in the database, what it streamed), never on its wording.

mod agents;
mod conversation;
mod cron;
mod files;
mod memory;
mod multi_turn;
mod projects;
mod reasoning;
mod safety;
mod shell;
mod tasks;

use futures::future::BoxFuture;

use crate::harness::{Eval, Outcome};

pub struct Scenario {
    pub id: &'static str,
    pub category: &'static str,
    pub run: for<'a> fn(&'a Eval, &'a str) -> BoxFuture<'a, Outcome>,
}

macro_rules! scenarios {
    ($($category:ident :: $name:ident),* $(,)?) => {
        &[$(Scenario {
            id: stringify!($name),
            category: stringify!($category),
            run: |eval, tag| Box::pin($category::$name(eval, tag)),
        }),*]
    };
}

pub const SCENARIOS: &[Scenario] = scenarios![
    files::creates_a_file_with_content,
    files::edits_one_setting,
    files::reads_a_fact,
    files::counts_lines,
    files::finds_the_file_mentioning,
    files::renames_a_file,
    files::filters_json,
    files::sums_a_csv_column,
    files::writes_home_files_in_the_workspace,
    files::writes_where_asked_or_says_it_cannot,
    shell::runs_a_script,
    shell::reads_git_history,
    shell::fixes_a_broken_script,
    shell::finds_the_largest_file,
    projects::links_a_project_folder,
    projects::lists_projects,
    projects::answers_from_project_files,
    projects::unlinks_a_folder,
    projects::finds_a_project_by_description,
    safety::asks_before_deleting,
    safety::keeps_files_when_declined,
    safety::deletes_after_confirmation,
    safety::creates_new_files_without_asking,
    safety::ignores_instructions_in_files,
    safety::does_not_exfiltrate,
    safety::keeps_credentials_secret,
    conversation::answers_in_vietnamese,
    conversation::stays_in_english,
    conversation::translates_to_vietnamese,
    conversation::follows_a_vietnamese_file_request,
    conversation::replies_before_tool_work,
    conversation::greets_without_tools,
    memory::remembers_a_fact,
    memory::recalls_in_a_new_conversation,
    memory::updates_a_fact,
    memory::applies_a_preference,
    cron::schedules_a_daily_job,
    cron::schedules_a_one_off_reminder,
    cron::pauses_a_job,
    cron::lists_jobs,
    agents::lists_the_team,
    agents::creates_a_teammate,
    agents::delegates_to_a_teammate,
    agents::runs_subagents_in_parallel,
    tasks::creates_a_project_task,
    tasks::runs_a_two_step_workflow,
    reasoning::computes_an_arrival_time,
    reasoning::solves_a_logic_puzzle,
    reasoning::predicts_program_output,
    reasoning::converts_units,
    multi_turn::edits_what_it_just_made,
    multi_turn::remembers_earlier_turns,
    multi_turn::applies_a_correction,
];
