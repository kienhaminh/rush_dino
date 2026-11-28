//! Every route the server serves, one line per method with what it is for.
use axum::{
    routing::{MethodFilter, MethodRouter},
    Router,
};

use crate::{commands, routes, AppState};

/// Who may call a route besides the operator (ADR 0063, 0064).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// The operator alone: an agent's caller token gets 403 `operator_only`.
    Operator,
    /// Also Main's own caller token (`Caller::is_main`): read-only system inspection and
    /// workspace management Main drives through the CLI. Any other agent's token gets 403
    /// `operator_only`.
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
    "/api/chat" {
        POST routes::chat::chat => "Send a chat message to Main and wait for the reply",
    }
    "/api/ws/dictation" {
        GET routes::dictation::socket => "Dictation WebSocket",
    }
    "/api/dictation/client" {
        GET routes::dictation::client => "Dictation client page",
    }
    "/api/dictation/capabilities" {
        GET routes::dictation::capabilities => Main "Dictation engines available here",
    }
    "/api/conversations" {
        GET routes::conversations::list_conversations => Main "List conversations",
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
    "/api/logs" {
        GET routes::logs::get_logs => Main "Read runtime logs",
    }
    "/api/metrics" {
        GET routes::metrics::get_metrics => Main "Usage and cost metrics",
    }
    "/api/metrics/prompt-cache" {
        GET routes::metrics_prompt_cache::get_prompt_cache => Main "Prompt cache metrics",
    }
    "/api/metrics/compare" {
        GET routes::metrics_compare::compare => Main "Compare metrics between periods",
    }
    "/api/metrics/bottlenecks" {
        GET routes::metrics_bottlenecks::bottlenecks => Main "Slowest tools and steps",
    }
    "/api/images" {
        POST routes::images::generate_image => Agent "Generate an image as the calling agent",
    }
    "/api/input-requests" {
        GET routes::input_requests::list_input_requests => Main "Questions waiting for the user",
    }
    "/api/input-requests/:request_id" {
        POST routes::input_requests::resolve_input_request => "Answer or cancel a waiting question",
    }
    "/api/runs" {
        GET routes::runs::list_runs => Agent "List runs",
        POST routes::runs::create_run => Agent "Start a run",
    }
    "/api/background-runs" {
        GET routes::background_runs::list_background_runs => Main "List background runs",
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
    "/api/runs/:id/steer" {
        POST routes::runs::steer_run => "Steer the active Main run",
    }
    "/api/runs/:id/wait" {
        GET routes::runs::wait_for_run => Agent "Wait for a run to finish",
    }
    "/api/system/summary" {
        GET routes::system::get_system_summary => Main "System summary",
    }
    "/api/system/host-metrics" {
        GET routes::system::get_host_metrics => Main "Host CPU, memory and disk",
    }
    "/api/system/doctor" {
        GET routes::system::get_doctor_report => Main "Doctor report",
    }
    "/api/system/capabilities" {
        GET routes::capabilities::get_capabilities => Agent "Installed local CLIs and provider connection capabilities",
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
        GET routes::soul_memory::get_soul_memory_state => Main "Soul and memory files",
    }
    "/api/system/soul-memory/file" {
        PATCH routes::soul_memory::patch_core_file => "Edit a core soul or memory file",
    }
    "/api/system/soul-memory/daily/:date" {
        PUT routes::soul_memory::put_daily_memory_file => "Write a daily memory file",
    }
    "/api/system/prompt" {
        GET routes::soul_memory::get_system_prompt => Main "Main's system prompt",
    }
    "/api/system/tools" {
        GET routes::soul_memory::get_registered_tools => Main "Registered agent tools",
    }
    "/api/agents" {
        GET routes::agents::list_agents => Agent "List agents",
        POST routes::agent_team::persist_agent => Agent "Create or update a peer bot",
    }
    "/api/agents/main" {
        GET routes::agents::get_main_agent => Agent "Get primary bot (main)",
        DELETE routes::agents::delete_main_agent => Main "Reject deleting primary bot (main)",
    }
    "/api/team-activity" {
        GET routes::team_activity::list_team_activity => Main "List agent team messages",
    }
    "/api/team-activity/:id" {
        GET routes::team_activity::get_team_activity_message => Main "Get an agent team message",
    }
    "/api/agents/progress" {
        GET routes::agent_progress::get_agent_progress => Main "Progress of working agents",
    }
    "/api/attention" {
        GET routes::attention::get_attention => Main "Unified operator attention inbox across approvals, bots, blockers, routines, and spend",
    }
    "/api/agent-loops" {
        GET routes::agent_loops::list_loops => Main "List recurring agent loops",
        POST routes::agent_loops::create_loop => "Create a recurring agent loop",
    }
    "/api/agent-loops/:id" {
        PATCH routes::agent_loops::update_loop => "Update a recurring agent loop",
        DELETE routes::agent_loops::delete_loop => "Delete a recurring agent loop",
    }
    "/api/agent-loops/:id/run" {
        POST routes::agent_loops::run_loop => "Trigger a recurring agent loop immediately",
    }
    "/api/agent-loops/:id/runs" {
        GET routes::agent_loops::list_loop_runs => Main "List execution history of a recurring agent loop",
    }
    "/api/agents/:id" {
        DELETE routes::agents::delete_agent => Main "Delete an agent",
    }
    "/api/agents/:id/assign" {
        POST routes::agent_team::assign_agent_work => Agent "Assign work to a peer bot",
    }
    "/api/agents/:id/handoff" {
        POST routes::agent_team::handoff_agent_work => Agent "Hand work off to a peer bot",
    }
    "/api/agents/:id/resume" {
        POST routes::agents::resume_agent => Main "Resume a paused agent",
    }
    "/api/agents/:id/runtime" {
        GET routes::agents::get_agent_runtime => Agent "Agent runtime state",
    }
    "/api/agents/:id/files/:filename" {
        PATCH routes::agents::update_agent_file => "Edit an agent workspace file",
    }
    "/api/tasks" {
        GET routes::bot_tasks::list_tasks => Agent "List Kanban board bot tasks",
        POST routes::bot_tasks::create_task => Agent "Create a Kanban board bot task",
    }
    "/api/tasks/:id" {
        GET routes::bot_tasks::get_task => Agent "Get one Kanban board bot task",
        PATCH routes::bot_tasks::update_task => Agent "Update a Kanban board bot task",
        DELETE routes::bot_tasks::delete_task => Agent "Delete a Kanban board bot task",
    }
    "/api/tasks/:id/dispatch" {
        POST routes::bot_tasks::dispatch_task => Agent "Dispatch a Kanban board task to a bot inbox",
    }
    "/api/agents/:id/memory" {
        GET routes::agents::get_agent_memory => Main "Read a peer bot's seat-scoped memory file",
        PUT routes::agents::put_agent_memory => "Update a peer bot's seat-scoped memory file",
    }
    "/api/agents/:id/telegram" {
        GET routes::telegram::get_connection => "Read a bot's Telegram connection status",
        PUT routes::telegram::connect => "Connect a bot to Telegram with a BotFather token",
        DELETE routes::telegram::disconnect => "Disconnect a bot from Telegram and remove its token",
    }
    "/api/agents/:id/telegram/pair" {
        POST routes::telegram::regenerate_pairing => "Generate a fresh one-time Telegram pairing code for a bot",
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
    "/api/conversations/:id" {
        GET routes::conversations::get_conversation => Main "Get a conversation",
    }
    "/api/conversations/:id/updates" {
        GET routes::conversations::get_updates => Main "Read incremental conversation display updates",
    }
    "/api/conversations/:id/events" {
        GET routes::conversations::get_events => "Watch conversation display invalidations",
    }
    "/api/conversations/:id/messages" {
        GET routes::conversations::get_messages => Main "Read an older conversation display page",
    }
    "/api/conversations/:id/compact" {
        POST routes::conversations::compact_conversation => "Manually compact a conversation",
    }
    "/api/dreams" {
        GET routes::dreams::list => Main "List a scope's dreams, newest first",
    }
    "/api/dreams/pending-skill-reviews" {
        GET routes::dreams::pending_skill_reviews => Main "List pending skill reviews across dream scopes",
    }
    "/api/dreams/skill-proposals" {
        GET routes::dreams::skill_proposals => Main "List review-only skill proposals for a dream scope",
    }
    "/api/dreams/skill-proposals/:id/decision" {
        POST routes::dreams::decide_skill_proposal => "Record a review decision on a skill proposal without changing the skill",
    }
    "/api/dreams/journal" {
        GET routes::dreams::journal => Main "List a scope's journal of dream changes, newest first",
    }
    "/api/dreams/journal/:id/undo" {
        POST routes::dreams::undo => "Undo a change the Dreamer applied, as wrong, unclear or not now",
    }
    "/api/dreams/records" {
        GET routes::dreams::records => Main "List a scope's derived Memory records and Guidance items",
    }
    "/api/dreams/records/:id/measurements" {
        GET routes::dreams::measurements => Main "List the Main turns measured for a Guidance item",
    }
    "/api/dreams/measurements/:id/label" {
        POST routes::dreams::label => "Hand-label a measured turn's opportunity and compliance",
    }
    "/api/dreams/calibration" {
        GET routes::dreams::calibration => Main "Compare Jev's Guidance judgments with the hand-labeled sample",
    }
    "/api/dreams/records/:id/cases" {
        GET routes::dreams::cases => Main "List the comprehension cases a Guidance item passed, rerun when the runtime model changes",
    }
    "/api/dreams/:id" {
        GET routes::dreams::get => Main "Read one dream",
    }
    "/api/dreams/:id/observations" {
        GET routes::dreams::observations => Main "List the Observations a dream extracted",
    }
    "/api/pinned-instructions" {
        GET routes::pinned_instructions::list => Main "List the user's active pinned instructions",
    }
    "/api/brain/changes" {
        GET routes::dreams::changes => "List Brain's changelog: what the bots added, edited, retired and deleted",
    }
    "/api/traces" {
        GET routes::traces::list_traces => Main "List traces",
    }
    "/api/traces/:trace_id/spans/:span_id/context" {
        GET routes::traces::get_context => Main "Get recorded model context",
    }
    "/api/traces/:trace_id" {
        GET routes::traces::get_trace => Main "Get a trace",
    }
    "/api/config" {
        GET routes::config::get_config => Main "Read config.toml; an agent gets secrets redacted",
        PATCH routes::config::patch_config => Main "Merge-patch config.toml; an agent only the keys Main may set",
    }
    "/api/typesafe/connection" {
        GET routes::config::typesafe_connection => Main "Read the last TypeSafe connection test",
    }
    "/api/typesafe/test-connection" {
        POST routes::config::test_typesafe_connection => "Test the TypeSafe connection",
    }
    "/api/credentials" {
        GET routes::config::get_credentials => "Read credentials, masked",
        PATCH routes::config::patch_credentials => "Merge-patch credentials.toml",
    }
    "/api/profiles" {
        GET routes::providers::list_profiles => Main "List provider profiles",
        POST routes::providers::create_profile => "Create a provider profile",
    }
    "/api/skills" {
        GET routes::skills::list_skills => Main "List installed skills",
        POST routes::skills::upsert_skill => Main "Install or update a skill",
    }
    "/api/skill-catalog" {
        GET routes::skills::skill_catalog => Main "Skills available to install",
    }
    "/api/skills/:name" {
        DELETE routes::skills::delete_skill => Main "Remove a skill",
    }
    "/api/mcp/status" {
        GET routes::mcp::get_mcp_status => Main "MCP server status",
    }
    "/api/spaces" {
        GET routes::spaces::list_spaces => Agent "List installed Spaces, installed and on or not",
    }
    "/api/spaces/catalog" {
        GET routes::spaces::list_space_catalog => Main "List bundled installable Space packages",
    }
    "/api/spaces/install" {
        POST routes::spaces::install_space => "Install a standalone Space module package from a path or git URL",
    }
    "/api/spaces/:id/toggle" {
        POST routes::spaces::toggle_space => "Switch a Space on or off in config.toml and live runtime",
    }
    "/api/spaces/:id/query" {
        POST routes::spaces::query_space => Main "Execute a read-only query function on an enabled Space",
    }
    "/api/spaces/:id/uninstall" {
        POST routes::spaces::uninstall_space => "Uninstall a Space that is off, after a backup",
    }
    "/api/spaces/build/repos" {
        GET routes::build_space::list_repos => Agent "List repositories tracked by Space Build",
        POST routes::build_space::register_repo => "Track a local folder in Space Build",
    }
    "/api/spaces/build/folders" {
        GET routes::build_space::browse_folders => "Browse directories on the machine when adding a Build project",
    }
    "/api/spaces/build/repos/:id" {
        PATCH routes::build_space::update_repo => "Rename a Build project",
        DELETE routes::build_space::delete_repo => "Remove a tracked repository from Space Build",
    }
    "/api/spaces/build/repos/:id/pin" {
        PUT routes::build_space::pin_repo => "Pin or unpin a Build project in the sidebar",
    }
    "/api/spaces/build/repos/:id/reviewed" {
        POST routes::build_space::review_repo => "Confirm a Build project's .git was reviewed after an in-place session",
    }
    "/api/spaces/build/repos/:id/disk" {
        GET routes::build_space::repo_disk => Agent "Measure a Build project's session worktrees on disk",
    }
    "/api/spaces/build/sessions" {
        GET routes::build_space::list_sessions => Agent "List Build Sessions",
        POST routes::build_space::create_session => "Create a Build Session with branch and conversation",
    }
    "/api/spaces/build/sessions/:id" {
        GET routes::build_space::get_session => Agent "Get Build Session detail, tasks, and peer messages",
        PATCH routes::build_space::update_session => Agent "Update Build Session status, title, or summary",
        DELETE routes::build_space::delete_session => "Delete a Build Session",
    }
    "/api/spaces/build/sessions/:id/pin" {
        PUT routes::build_space::pin_session => "Pin or unpin a Build Session in the sidebar",
    }
    "/api/spaces/build/sessions/:id/git" {
        GET routes::build_space::get_session_git => "Read a Build Session branch's changes, pull request, checks and reviews",
    }
    "/api/spaces/build/sessions/:id/tree" {
        GET routes::build_space::get_session_tree => "List a Build Session project's files",
    }
    "/api/spaces/build/sessions/:id/file" {
        GET routes::build_space::get_session_file => "Read one file of a Build Session project",
    }
    "/api/spaces/build/sessions/:id/raw" {
        GET routes::build_space::get_session_raw => "Read one raster image of a Build Session project",
    }
    "/api/spaces/build/sessions/:id/processes" {
        GET routes::build_space::get_session_processes => "List the background processes started for a Build Session",
    }
    "/api/spaces/build/sessions/:id/diff" {
        GET routes::build_space::get_session_diff => "Read one file's diff on a Build Session branch",
    }
    "/api/spaces/build/sessions/:id/disk" {
        GET routes::build_space::session_disk => Agent "Measure a Build Session's worktree on disk",
    }
    "/api/spaces/build/sessions/:id/messages" {
        POST routes::build_space::send_session_message => "Send or steer an operator prompt inside a Build Session",
    }
    "/api/spaces/research/projects" {
        GET routes::research_space::list_projects => Agent "List Research projects",
        POST routes::research_space::create_project => "Add a local folder as a Research project",
    }
    "/api/spaces/research/projects/:id" {
        GET routes::research_space::get_project => Agent "Get a Research project with its experiments, runs, and papers",
        PATCH routes::research_space::update_project => "Rename a Research project or change its primary metric",
        DELETE routes::research_space::delete_project => "Remove a Research project without touching its folder",
    }
    "/api/spaces/research/projects/:id/papers" {
        POST routes::research_space::create_paper => Agent "Record a paper for a Research project",
    }
    "/api/spaces/research/papers/:id" {
        DELETE routes::research_space::delete_paper => "Remove a recorded Research paper",
    }
    "/api/spaces/research/experiments" {
        GET routes::research_space::list_experiments => Agent "List Research experiments",
        POST routes::research_space::create_experiment => "Create a Research experiment with its branch and conversation",
    }
    "/api/spaces/research/experiments/:id" {
        GET routes::research_space::get_experiment => Agent "Get a Research experiment with runs, papers, and team messages",
        PATCH routes::research_space::update_experiment => Agent "Update a Research experiment's status, hypothesis, command, or summary",
        DELETE routes::research_space::delete_experiment => "Delete a Research experiment",
    }
    "/api/spaces/research/experiments/:id/messages" {
        POST routes::research_space::send_experiment_message => "Send or steer an operator prompt inside a Research experiment",
    }
    "/api/spaces/research/experiments/:id/runs" {
        POST routes::research_space::create_run => Agent "Record a run of a Research experiment",
    }
    "/api/spaces/research/runs/:id" {
        PATCH routes::research_space::update_run => Agent "Update a recorded Research run",
    }
    "/api/spaces/build/bootstrap-team" {
        POST routes::build_space::bootstrap_team => "Create starter Architect, Builder, and Reviewer bots in SQLite",
    }
    "/api/spaces/office/pages" {
        GET routes::office_space::list_pages => Agent "List Office pages, Trash included",
        POST routes::office_space::create_page => Agent "Create an Office page; a bot writes its own pages in Team",
    }
    "/api/spaces/office/pages/:id" {
        GET routes::office_space::get_page => Agent "Get an Office page with its properties and blocks",
        PATCH routes::office_space::update_page => Agent "Edit an Office page, or move it to or from Trash; a bot edits only its own pages",
        DELETE routes::office_space::delete_page => "Delete an Office page in Trash for good",
    }
    "/api/spaces/office/pages/:id/messages" {
        POST routes::office_space::ask_about_page => "Ask Main about an Office page, or steer its turn",
    }
    "/api/spaces/design/files" {
        GET routes::design_space::list_files => Agent "List Design files",
        POST routes::design_space::register_file => "Register a local folder as a Design file",
    }
    "/api/spaces/design/files/:id" {
        GET routes::design_space::get_file => Agent "Get a Design file with its pages and frames",
        PATCH routes::design_space::update_file => "Rename a Design file",
        DELETE routes::design_space::delete_file => "Remove a Design file without touching its folder",
    }
    "/api/spaces/design/files/:id/frame" {
        GET routes::design_space::get_frame => Agent "Read one listed frame of a Design file",
    }
    "/api/spaces/design/files/:id/messages" {
        POST routes::design_space::send_message => "Send or steer a message to Main on a Design file",
    }
    "/api/profiles/:id" {
        PUT routes::providers::update_profile => "Update a provider profile",
        DELETE routes::providers::delete_profile => "Delete a provider profile",
    }
    "/api/providers/:profile_id/models" {
        GET routes::providers::list_provider_models => Main "List a provider's models",
    }
    "/api/providers/usage" {
        GET routes::metrics_subscriptions::get_usage => Main "Read provider subscription usage",
    }
    "/api/providers/:profile_id/verify" {
        GET routes::providers::verify_provider_connection => Main "Check a provider connection",
    }
    "/api/providers/:profile_id/connection" {
        GET routes::providers::provider_connection => Main "Read a profile's last connection test",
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
        GET routes::providers::connect_profile_oauth_status => Main "Read how a provider sign-in finished at the local callback",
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
        GET routes::version::check_version => Main "Check for a newer release",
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
