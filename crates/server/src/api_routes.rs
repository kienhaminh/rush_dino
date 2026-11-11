//! Every route the server serves, one line per method with what it is for.
use axum::{
    routing::{MethodFilter, MethodRouter},
    Router,
};

use crate::{commands, orchestration, routes, telegram, ws, AppState};

/// Who may call a route besides the operator (ADR 0063, 0064).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// The operator alone: an agent's caller token gets 403 `operator_only`.
    Operator,
    /// Also Main's own caller token (`Caller::is_main`): workspace management Main drives through
    /// the CLI. Any other agent's token gets 403 `operator_only`; a Project-scoped route still
    /// binds Main to the Project it works in.
    Main,
    /// Also any agent through its caller token; the route narrows the call to that agent.
    Agent,
}

/// One method on one path.
#[derive(Debug, Clone, Copy)]
pub struct Route {
    pub path: &'static str,
    pub method: &'static str,
    pub access: Access,
}

/// How `method` on the matched `path` may be called; an unknown route is the operator's.
pub fn access(method: &axum::http::Method, path: &str) -> Access {
    ROUTES
        .iter()
        .find(|route| route.path == path && route.method == method.as_str())
        .map_or(Access::Operator, |route| route.access)
}

/// Agent routes that only read although they are not `GET`: their domain functions narrow a
/// background session to reads (the catalog to read capabilities, recall without the inbox).
const READING_POSTS: [&str; 2] = ["/api/commands/v1/invoke", "/api/agent-tools/:kind"];

/// Whether `method` on the matched `path` only reads, which is all a background session may do
/// (ADR 0013).
pub fn reads(method: &axum::http::Method, path: &str) -> bool {
    *method == axum::http::Method::GET
        || (*method == axum::http::Method::POST && READING_POSTS.contains(&path))
}

/// A route is the operator's unless its line says `Main` or `Agent` before the purpose.
macro_rules! api_routes {
    (@access) => { Access::Operator };
    (@access $access:ident) => { Access::$access };
    ($($path:literal { $($method:ident $handler:path => $($access:ident)? $purpose:literal),+ $(,)? })*) => {
        pub(crate) fn router() -> Router<AppState> {
            Router::new()
                $(.route($path, MethodRouter::new()$(.on(MethodFilter::$method, $handler))+))*
        }

        /// Every route with who may call it; a test walks it to keep agents off operator routes.
        pub const ROUTES: &[Route] = &[
            $($(Route {
                path: $path,
                method: stringify!($method),
                access: api_routes!(@access $($access)?),
            },)+)*
        ];
    };
}

api_routes! {
    "/healthz" {
        GET routes::health::healthz => "Liveness probe",
    }
    "/api/commands/v1/catalog" {
        GET commands::http::list => Agent "List the documented commands",
    }
    "/api/commands/v1/catalog/:command_id" {
        GET commands::http::describe => Agent "Describe one command contract",
    }
    "/api/commands/v1/invoke" {
        POST commands::http::invoke => Agent "Invoke a command by envelope",
    }
    "/api/commands/v1/tasks" {
        POST commands::http::tasks => "Admit a new task",
    }
    "/api/commands/v1/receipts/:request_id" {
        GET commands::http::receipt => Agent "Read a command receipt after a lost response",
    }
    "/api/commands/v1/tasks/:task_id/events" {
        GET commands::http::task_events => "Task events after a cursor",
    }
    "/api/commands/v1/tasks/:task_id/executions/:execution_id" {
        GET commands::http::task_execution => "One task execution",
    }
    "/api/commands/v1/tasks/:task_id/artifacts/:artifact_id" {
        GET commands::http::task_artifact => "One task artifact",
    }
    "/api/chat" {
        POST routes::chat::chat => "Send a chat message to Main and wait for the reply",
    }
    "/api/ws/chat" {
        GET ws::ws_chat => "Chat WebSocket",
    }
    "/api/ws/dictation" {
        GET routes::dictation::socket => "Dictation WebSocket",
    }
    "/api/dictation/client" {
        GET routes::dictation::client => "Dictation client page",
    }
    "/api/dictation/capabilities" {
        GET routes::dictation::capabilities => "Dictation engines available here",
    }
    "/api/conversations" {
        GET routes::conversations::list_conversations => "List conversations",
        POST routes::conversations::create_conversation => "Create a conversation",
    }
    "/api/sessions" {
        GET routes::sessions::list_sessions => Agent "List chat sessions",
    }
    "/api/agent-sessions" {
        GET routes::sessions::list_agent_sessions => Agent "List agent sessions",
    }
    "/api/sessions/:id" {
        GET routes::sessions::get_session => Agent "Get a session with its messages",
    }
    "/api/sessions/:id/reset" {
        POST routes::sessions::reset_session => Main "Clear a session's history",
    }
    "/api/sessions/:id/runs" {
        GET routes::runs::list_session_runs => Main "List a session's runs",
    }
    "/api/cron" {
        GET routes::cron::list_cron_jobs => Agent "List cron jobs",
        POST routes::cron::create_cron_job => Agent "Create a cron job",
    }
    "/api/cron/:id" {
        GET routes::cron::get_cron_job => Agent "Get a cron job",
        PATCH routes::cron::update_cron_job => Agent "Update a cron job",
        DELETE routes::cron::delete_cron_job => Agent "Delete a cron job",
    }
    "/api/cron/:id/pause" {
        POST routes::cron::pause_cron_job => Agent "Pause a cron job",
    }
    "/api/cron/:id/resume" {
        POST routes::cron::resume_cron_job => Agent "Resume a cron job",
    }
    "/api/cron/:id/run" {
        POST routes::cron::run_cron_job => Agent "Run a cron job now",
    }
    "/api/cron/:id/runs" {
        GET routes::cron::list_cron_runs => Agent "List a cron job's runs",
    }
    "/api/logs" {
        GET routes::logs::get_logs => "Read runtime logs",
    }
    "/api/metrics" {
        GET routes::metrics::get_metrics => "Usage and cost metrics",
    }
    "/api/metrics/prompt-cache" {
        GET routes::metrics_prompt_cache::get_prompt_cache => "Prompt cache metrics",
    }
    "/api/metrics/compare" {
        GET routes::metrics_compare::compare => "Compare metrics between periods",
    }
    "/api/metrics/bottlenecks" {
        GET routes::metrics_bottlenecks::bottlenecks => "Slowest tools and steps",
    }
    "/api/images" {
        POST routes::images::generate_image => Agent "Generate an image as the calling agent",
    }
    "/api/input-requests" {
        GET routes::input_requests::list_input_requests => "Questions waiting for the user",
    }
    "/api/input-requests/:request_id" {
        POST routes::input_requests::resolve_input_request => "Answer or cancel a waiting question",
    }
    "/api/runs" {
        GET routes::runs::list_runs => Agent "List runs",
        POST routes::runs::create_run => Agent "Start a run",
    }
    "/api/background-runs" {
        GET routes::background_runs::list_background_runs => "List background runs",
        POST routes::background_runs::create_background_run => "Start a background run",
    }
    "/api/runs/:id" {
        GET routes::runs::get_run => Agent "Get a run",
    }
    "/api/runs/:id/summary" {
        POST routes::runs::summarize_run => "Title a completed run",
    }
    "/api/runs/:id/abort" {
        POST routes::runs::abort_run => Main "Abort a run",
    }
    "/api/runs/:id/wait" {
        GET routes::runs::wait_for_run => Agent "Wait for a run to finish",
    }
    "/api/system/summary" {
        GET routes::system::get_system_summary => "System summary",
    }
    "/api/system/host-metrics" {
        GET routes::system::get_host_metrics => "Host CPU, memory and disk",
    }
    "/api/system/doctor" {
        GET routes::system::get_doctor_report => "Doctor report",
    }
    "/api/system/kill-switch" {
        GET routes::kill_switch::get_kill_switch => Agent "Kill switch state",
        POST routes::kill_switch::set_kill_switch => Agent "Engage or release the kill switch; an agent may only engage it",
    }
    "/api/web/launch-tokens" {
        POST routes::browser_sessions::issue => "Issue a one-time launch token for the web workspace",
    }
    "/api/web/launch-tokens/redeem" {
        POST routes::browser_sessions::redeem => "Spend a launch token for the loopback dev gateway's own session",
    }
    "/api/system/thinking-level" {
        PATCH routes::system::patch_thinking_level => "Set the thinking level",
    }
    "/api/agent-tools/:kind" {
        POST routes::agent_tools::run => Agent "Run a recall or inbox tool as the calling agent, or as Main",
    }
    "/api/system/soul-memory" {
        GET routes::soul_memory::get_soul_memory_state => "Soul and memory files",
    }
    "/api/system/soul-memory/file" {
        PATCH routes::soul_memory::patch_core_file => "Edit a core soul or memory file",
    }
    "/api/system/soul-memory/daily/:date" {
        PUT routes::soul_memory::put_daily_memory_file => "Write a daily memory file",
    }
    "/api/system/prompt" {
        GET routes::soul_memory::get_system_prompt => "Main's system prompt",
    }
    "/api/system/tools" {
        GET routes::soul_memory::get_registered_tools => "Registered agent tools",
    }
    "/api/agents" {
        GET routes::agents::list_agents => Agent "List agents",
        POST routes::agent_team::persist_agent => Main "Create or update an agent",
    }
    "/api/team-activity" {
        GET routes::team_activity::list_team_activity => "List agent team messages",
    }
    "/api/team-activity/:id" {
        GET routes::team_activity::get_team_activity_message => "Get an agent team message",
    }
    "/api/agents/progress" {
        GET routes::agent_progress::get_agent_progress => "Progress of working agents",
    }
    "/api/agents/:id" {
        DELETE routes::agents::delete_agent => Main "Delete an agent",
    }
    "/api/agents/:id/assign" {
        POST routes::agent_team::assign_agent_work => Main "Assign work to an agent",
    }
    "/api/agents/:id/handoff" {
        POST routes::agent_team::handoff_agent_work => Main "Hand work off to an agent",
    }
    "/api/agents/:id/resume" {
        POST routes::agents::resume_agent => Main "Resume a paused agent",
    }
    "/api/agents/:id/avatar.lottie.json" {
        GET routes::agents::get_agent_avatar => "Agent avatar animation",
    }
    "/api/agents/:id/runtime" {
        GET routes::agents::get_agent_runtime => Agent "Agent runtime state",
    }
    "/api/agents/:id/files/:filename" {
        PATCH routes::agents::update_agent_file => "Edit an agent workspace file",
    }
    "/api/background-processes" {
        GET routes::background_processes::list => Agent "List the background processes the caller sees",
        POST routes::background_processes::start => Agent "Start a background process as the caller",
    }
    "/api/background-processes/:id" {
        GET routes::background_processes::get => Agent "Get a background process",
    }
    "/api/background-processes/:id/logs" {
        GET routes::background_processes::logs => Agent "Read a background process's output",
    }
    "/api/background-processes/:id/wait" {
        POST routes::background_processes::wait => Agent "Wait for a background process's output line or exit",
    }
    "/api/background-processes/:id/stop" {
        POST routes::background_processes::stop => Agent "Stop a background process and its process group",
    }
    "/api/projects/:project/folders/:folder/delegation-worktrees" {
        GET routes::delegation_worktrees::list => "List retained delegation worktrees",
    }
    "/api/projects/:project/folders/:folder/delegation-worktrees/gc" {
        POST routes::delegation_worktrees::gc => "Remove merged, clean, inactive delegation worktrees",
    }
    "/api/projects/:project/folders/:folder/delegation-worktrees/:assignment" {
        DELETE routes::delegation_worktrees::remove => "Remove an unchanged delegation worktree",
    }
    "/api/environments" {
        GET routes::environments::list_environments => Main "List runnable environments",
        POST routes::environments::create_environment => Main "Create a project environment and start it",
    }
    "/api/environments/:id" {
        GET routes::environments::get_environment => Main "Get an environment",
        DELETE routes::environments::remove_environment => Main "Stop an environment and remove its worktree",
    }
    "/api/environments/:id/start" {
        POST routes::environments::start_environment => Main "Start an environment's services",
    }
    "/api/environments/:id/stop" {
        POST routes::environments::stop_environment => Main "Stop an environment's services",
    }
    "/api/environments/:id/logs" {
        GET routes::environments::environment_logs => Main "Tail an environment service log",
    }
    "/api/environments/:id/handoff" {
        GET routes::environments::handoff_preflight => "What a handoff of an environment would meet",
        POST routes::environments::hand_off_environment => "Open a draft PR, merge or discard an environment",
    }
    "/api/projects" {
        GET routes::projects::list_projects => Agent "List projects",
        POST routes::projects::create_project => Main "Create a project",
    }
    "/api/projects/:id" {
        GET routes::projects::get_project => Agent "Get a project",
        PATCH routes::projects::update_project => Main "Update a project",
        DELETE routes::projects::delete_project => Main "Delete a project",
    }
    "/api/projects/:id/workflows" {
        GET routes::projects::list_project_workflows => "List a project's workflows",
        POST routes::projects::link_project_workflow => "Link a workflow to a project",
    }
    "/api/projects/:id/workflows/:workflow_id" {
        DELETE routes::projects::unlink_project_workflow => "Unlink a workflow from a project",
    }
    "/api/projects/:id/folders" {
        GET routes::projects::list_project_folders => "List a project's folders",
        POST routes::projects::add_project_folder => "Add a folder to a project",
    }
    "/api/projects/:id/folders/:folder_id" {
        DELETE routes::projects::delete_project_folder => "Remove a folder from a project",
    }
    "/api/projects/:id/library/uploads" {
        GET routes::library::uploads => "List a project's library uploads",
        POST routes::library::upload => "Upload a file to a project's library",
    }
    "/api/projects/:id/library/uploads/:name/text" {
        GET routes::library::upload_text => "Extracted text of a library upload",
    }
    "/api/projects/:id/library/documents" {
        GET routes::library::documents => "List a project's library documents",
    }
    "/api/projects/:id/library/marks" {
        GET routes::library::marks => "List the outdated marks and link repairs Project dreams keep on a project's library documents",
    }
    "/api/projects/:id/library/documents/text" {
        GET routes::library::document_text => "Extracted text of a library document",
    }
    "/api/projects/:id/specs" {
        GET routes::specs::list => Agent "List a project's specs",
    }
    "/api/projects/:id/specs/:slug" {
        GET routes::specs::get => Agent "Get a spec",
    }
    "/api/projects/:id/specs/:slug/draft" {
        POST routes::specs::draft => Agent "Open or replace a spec's draft",
    }
    "/api/projects/:id/specs/:slug/submit" {
        POST routes::specs::submit => Agent "Submit a spec's draft for approval",
    }
    "/api/projects/:id/specs/:slug/revisions/:revision/decision" {
        POST routes::specs::decide => "Accept or reject a spec revision",
    }
    "/api/projects/:id/specs/:slug/retire" {
        POST routes::specs::retire => "Retire a spec",
    }
    "/api/projects/:id/specs/:slug/reinstate" {
        POST routes::specs::reinstate => "Reinstate a retired spec",
    }
    "/api/projects/:id/conversations" {
        GET routes::projects::list_project_conversations => "List a project's conversations",
    }
    "/api/workflow-templates" {
        GET orchestration::workflows_api::templates_list => "List workflow templates",
    }
    "/api/workflow-templates/commands" {
        POST orchestration::workflows_api::template_command => "Run a workflow template command",
    }
    "/api/processes" {
        GET orchestration::process::list => Main "List reusable workflows",
        POST orchestration::process::create => Main "Create a reusable workflow",
    }
    "/api/processes/:id/approve" {
        POST orchestration::process::approve => "Approve a reusable workflow",
    }
    "/api/processes/:id" {
        PUT orchestration::process::update => Main "Update a reusable workflow",
        DELETE orchestration::process::delete => Main "Delete a reusable workflow",
    }
    "/api/tasks" {
        GET orchestration::task::list => Agent "List tasks",
        POST orchestration::task::create => Agent "Create a task",
    }
    "/api/tasks/ideas" {
        POST orchestration::task_preparation::create_idea => Agent "Start a task from an idea",
    }
    "/api/tasks/:id" {
        GET orchestration::task::get => Agent "Get a task",
        PUT orchestration::task::update => Agent "Update a draft task",
        DELETE orchestration::task::delete => Agent "Delete a task",
    }
    "/api/tasks/:id/commands" {
        POST orchestration::task::command => Agent "Start, resume, cancel a task, answer its preparation or approve its proposal",
    }
    "/api/workflows" {
        GET orchestration::workflows_api::list => Agent "List workflows",
        POST orchestration::workflows_api::create => Agent "Create a workflow",
    }
    "/api/workflows/:id" {
        GET orchestration::workflows_api::get => Agent "Get a workflow",
    }
    "/api/workflows/:id/commands" {
        POST orchestration::workflows_api::command => Agent "Pause, resume, cancel or retry a workflow",
    }
    "/api/workflows/:id/nodes" {
        GET orchestration::workflows_api::nodes => Agent "List a workflow's nodes",
    }
    "/api/workflows/:id/nodes/:node_id/attempts" {
        GET orchestration::workflows_api::node_attempts => Agent "List a workflow node's attempts",
    }
    "/api/workflows/:id/events" {
        GET orchestration::workflows_api::events => Agent "List a workflow's events",
    }
    "/api/conversations/:id" {
        GET routes::conversations::get_conversation => "Get a conversation",
    }
    "/api/conversations/:id/compact" {
        POST routes::conversations::compact_conversation => "Manually compact a conversation",
    }
    "/api/conversations/:id/refresh-prompt" {
        POST routes::conversations::refresh_conversation_prompt => "Rebind a conversation Epoch (tests and tooling; product uses Dreaming maintenance)",
    }
    "/api/dreams" {
        GET routes::dreams::list => "List a scope's dreams, newest first",
        POST routes::dreams::start => "Start a dream of a scope (operator trigger)",
    }
    "/api/dreams/pending-skill-reviews" {
        GET routes::dreams::pending_skill_reviews => "List pending skill reviews across dream scopes",
    }
    "/api/dreams/skill-proposals" {
        GET routes::dreams::skill_proposals => "List review-only skill proposals for a dream scope",
    }
    "/api/dreams/skill-proposals/:id/decision" {
        POST routes::dreams::decide_skill_proposal => "Record a review decision on a skill proposal without changing the skill",
    }
    "/api/dreams/journal" {
        GET routes::dreams::journal => "List a scope's journal of dream changes, newest first",
    }
    "/api/dreams/journal/:id/approve" {
        POST routes::dreams::approve => "Approve a dream proposal against the record version it was proposed on",
    }
    "/api/dreams/journal/:id/reject" {
        POST routes::dreams::reject => "Reject a dream proposal as wrong, unclear or not now",
    }
    "/api/dreams/journal/:id/undo" {
        POST routes::dreams::undo => "Undo an applied dream change as wrong, unclear or not now",
    }
    "/api/dreams/records" {
        GET routes::dreams::records => "List a scope's derived Memory records and Guidance items",
    }
    "/api/dreams/records/:id/measurements" {
        GET routes::dreams::measurements => "List the Main turns measured for a Guidance item",
    }
    "/api/dreams/measurements/:id/label" {
        POST routes::dreams::label => "Hand-label a measured turn's opportunity and compliance",
    }
    "/api/dreams/calibration" {
        GET routes::dreams::calibration => "Compare Jev's Guidance judgments with the hand-labeled sample",
    }
    "/api/dreams/records/:id/cases" {
        GET routes::dreams::cases => "List the comprehension cases a Guidance item passed, rerun when the runtime model changes",
    }
    "/api/dreams/:id" {
        GET routes::dreams::get => "Read one dream",
    }
    "/api/dreams/:id/observations" {
        GET routes::dreams::observations => "List the Observations a dream extracted",
    }
    "/api/pinned-instructions" {
        GET routes::pinned_instructions::list => "List the user's active pinned instructions",
        POST routes::pinned_instructions::create => "Pin an instruction, superseding the pin on its claim key",
    }
    "/api/pinned-instructions/:id" {
        PATCH routes::pinned_instructions::edit => "Edit a pinned instruction",
        DELETE routes::pinned_instructions::remove => "Remove a pinned instruction",
    }
    "/api/conversations/:conversation_id/messages/:message_id/panels/:panel_id/state" {
        GET routes::panels::get_state => "Read saved panel controls",
        PUT routes::panels::save_state => "Save panel controls at an expected version",
    }
    "/api/conversations/:conversation_id/messages/:message_id/panels/:panel_id/actions" {
        POST routes::panels::action => "Validate a panel navigation action",
    }
    "/api/epochs" {
        GET routes::epochs::list_epochs => "List epochs",
    }
    "/api/epochs/retention" {
        GET routes::epoch_retention::preview => "Preview epoch retention cleanup",
        POST routes::epoch_retention::cleanup => "Delete epochs past retention",
    }
    "/api/epochs/:a/diff/:b" {
        GET routes::epochs::diff_epochs => "Diff two epochs",
    }
    "/api/experiments" {
        GET routes::experiments::list_experiments => "List experiments",
        POST routes::experiments::create_experiment => "Create an experiment",
    }
    "/api/experiments/:id" {
        GET routes::experiments::get_experiment => "Get an experiment",
    }
    "/api/experiments/:id/archive" {
        POST routes::experiments::archive_experiment => "Archive an experiment",
    }
    "/api/experiments/:id/models" {
        PUT routes::experiments::set_models => "Set an experiment's models",
    }
    "/api/experiments/:id/stop" {
        POST routes::experiments::stop_trials => "Stop an experiment's trials",
    }
    "/api/experiments/:id/trials" {
        POST routes::trials::run_trials => "Run trials",
    }
    "/api/experiments/:id/inputs/:input_id" {
        GET routes::trials::get_input_trials => "Trials for one input",
    }
    "/api/experiments/:id/trials/:trial_id/diff" {
        GET routes::trials::get_trial_diff => "Diff of a trial's changes",
    }
    "/api/experiments/:id/trials/:trial_id/apply" {
        POST routes::trials::apply_trial => "Apply a trial's changes",
    }
    "/api/experiments/:id/results" {
        GET routes::trial_results::get_results => "Experiment results",
    }
    "/api/experiments/:id/suite-runs" {
        POST routes::suites::run_suite => "Run a suite with an experiment's models",
    }
    "/api/suites" {
        GET routes::suites::list_suites => "List suites",
        POST routes::suites::create_suite => "Create a suite",
    }
    "/api/suites/:id" {
        GET routes::suites::get_suite => "Get a suite",
    }
    "/api/suites/:id/versions" {
        POST routes::suites::add_version => "Add a suite version",
    }
    "/api/suites/:id/versions/:version/fixtures" {
        GET routes::suites::get_web_fixtures => "Web fixtures of a suite version",
    }
    "/api/suites/:id/archive" {
        POST routes::suites::archive_suite => "Archive a suite",
    }
    "/api/suites/:id/schedules" {
        POST routes::suites::create_schedule => "Schedule a suite",
    }
    "/api/suite-schedules/:id" {
        PUT routes::suites::update_schedule => "Update a suite schedule",
    }
    "/api/suite-runs/:run_id" {
        GET routes::suites::get_suite_run => "Get a suite run",
    }
    "/api/traces" {
        GET routes::traces::list_traces => "List traces",
    }
    "/api/traces/:trace_id/spans/:span_id/context" {
        GET routes::traces::get_context => "Get recorded model context",
    }
    "/api/traces/:trace_id" {
        GET routes::traces::get_trace => "Get a trace",
    }
    "/api/graph/facts" {
        GET routes::graph::facts => "List knowledge graph facts",
    }
    "/api/graph/facts/:id" {
        DELETE routes::graph::delete_fact => "Delete a knowledge graph fact",
    }
    "/api/config" {
        GET routes::config::get_config => Main "Read config.toml; an agent gets secrets redacted",
        PATCH routes::config::patch_config => Main "Merge-patch config.toml; an agent only the keys Main may set",
    }
    "/api/typesafe/connection" {
        GET routes::config::typesafe_connection => "Read the last TypeSafe connection test",
    }
    "/api/typesafe/test-connection" {
        POST routes::config::test_typesafe_connection => "Test the TypeSafe connection",
    }
    "/api/credentials" {
        GET routes::config::get_credentials => "Read credentials, masked",
        PATCH routes::config::patch_credentials => "Merge-patch credentials.toml",
    }
    "/api/profiles" {
        GET routes::providers::list_profiles => "List provider profiles",
        POST routes::providers::create_profile => "Create a provider profile",
    }
    "/api/skills" {
        GET routes::skills::list_skills => Main "List installed skills",
        POST routes::skills::upsert_skill => Main "Install or update a skill",
    }
    "/api/studios" {
        GET routes::studios::list => "List Studios",
    }
    "/api/studios/:id" {
        GET routes::studios::detail => "Read a Studio and its revisions",
        DELETE routes::studios::delete => "Delete a Studio and its bundles",
    }
    "/api/studios/:id/revisions" {
        POST routes::studios::publish => "Publish an operator-written Studio revision",
    }
    "/api/studios/:id/revisions/:revision/decision" {
        POST routes::studios::decide => "Approve or reject a revision's permissions",
    }
    "/api/studios/:id/revisions/:revision/activate" {
        POST routes::studios::activate => "Run an earlier or later ready revision",
    }
    "/api/studios/:id/revisions/:revision/files/*path" {
        GET routes::studios::file => "Read a ready revision's file with its policy",
    }
    "/api/studios/:id/storage" {
        GET routes::studios::storage_list => "List a Studio's storage keys for a revision",
    }
    "/api/studios/:id/storage/:key" {
        GET routes::studios::storage_get => "Read a Studio storage value",
        PUT routes::studios::storage_set => "Write or remove a Studio storage value",
    }
    "/api/studios/:id/sessions" {
        POST routes::studios::open_session => "Open the Studio session for a Project or none",
    }
    "/api/studios/:id/sessions/:conversation/state" {
        PUT routes::studios::publish_state => "Publish the app's state summary",
    }
    "/api/studios/:id/sessions/:conversation/messages" {
        POST routes::studios::send_message => "Admit a Run in the Studio session",
    }
    "/api/studios/:id/sessions/:conversation/actions" {
        GET routes::studios::pending_actions => "Claim Studio action calls for the open page",
        DELETE routes::studios::close_actions => "Tell waiting action calls the page closed",
    }
    "/api/studios/:id/sessions/:conversation/actions/:call" {
        POST routes::studios::resolve_action => "Return the app's result for an action call",
    }
    "/api/studios/:id/sessions/:conversation/files" {
        GET routes::studios::project_files_list => "List the bound Project's managed files",
    }
    "/api/studios/:id/sessions/:conversation/files/*path" {
        GET routes::studios::project_file_read => "Read a bound Project's managed text file",
        PUT routes::studios::project_file_write => "Write a bound Project's managed text file",
    }
    "/api/skill-catalog" {
        GET routes::skills::skill_catalog => Main "Skills available to install",
    }
    "/api/skills/:name" {
        DELETE routes::skills::delete_skill => Main "Remove a skill",
    }
    "/api/mcp/status" {
        GET routes::mcp::get_mcp_status => "MCP server status",
    }
    "/api/telegram/mtproto/test" {
        POST telegram::mtproto::test_connection => "Test saved Telegram MTProto credentials",
    }
    "/api/telegram/status" {
        GET telegram::status => "Telegram connection status",
    }
    "/api/channels/telegram/metrics" {
        GET telegram::metrics::get_metrics => "Telegram channel metrics",
    }
    "/api/telegram/pairing" {
        GET telegram::pairing::get_pairing => "Telegram pairing state",
        POST telegram::pairing::create_pairing => "Start Telegram pairing",
        DELETE telegram::pairing::cancel_pairing => "Cancel Telegram pairing",
    }
    "/api/telegram/pairing/users/:user_id" {
        DELETE telegram::pairing::revoke_user => "Revoke a paired Telegram user",
    }
    "/api/profiles/:id" {
        PUT routes::providers::update_profile => "Update a provider profile",
        DELETE routes::providers::delete_profile => "Delete a provider profile",
    }
    "/api/providers/:profile_id/models" {
        GET routes::providers::list_provider_models => "List a provider's models",
    }
    "/api/providers/usage" {
        GET routes::metrics_subscriptions::get_usage => "Read provider subscription usage",
    }
    "/api/providers/:profile_id/verify" {
        GET routes::providers::verify_provider_connection => "Check a provider connection",
    }
    "/api/providers/:profile_id/connection" {
        GET routes::providers::provider_connection => "Read a profile's last connection test",
    }
    "/api/providers/:profile_id/test-connection" {
        POST routes::providers::test_provider_connection => "Send a short real inference request with the model Main chat picked for a profile",
    }
    "/api/providers/:profile_id/connect-oauth/start" {
        POST routes::providers::connect_profile_oauth_start => "Start OAuth for a provider profile",
    }
    "/api/providers/:profile_id/connect-oauth/complete" {
        POST routes::providers::connect_profile_oauth_complete => "Finish OAuth for a provider profile",
    }
    "/api/providers/:profile_id/connect-oauth/status" {
        GET routes::providers::connect_profile_oauth_status => "Read how a provider sign-in finished at the local callback",
    }
    "/api/providers/openrouter/connect/start" {
        POST routes::openrouter_oauth::connect_start => "Start connecting OpenRouter",
    }
    "/api/providers/openrouter/connect/complete" {
        POST routes::openrouter_oauth::connect_complete => "Finish connecting OpenRouter",
    }
    "/api/providers/openrouter/connect/cancel" {
        POST routes::openrouter_oauth::connect_cancel => "Cancel connecting OpenRouter",
    }
    "/api/version/check" {
        GET routes::version::check_version => "Check for a newer release",
    }
    "/api/version/prepare" {
        POST crate::update_maintenance::prepare_handler => "Prepare an idle server for an update",
    }
    "/api/version/cancel" {
        POST crate::update_maintenance::cancel_handler => "Release update maintenance",
    }
    "/api/version/upgrade" {
        POST routes::version::trigger_upgrade => "Upgrade to the newest release",
    }
    "/api/version/restart" {
        POST routes::version::trigger_restart => "Restart the server",
    }
    "/api/version/skip" {
        POST routes::version::skip_version => "Skip a release",
    }
}
