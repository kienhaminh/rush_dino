//! Every route the server serves, one line per method with what it is for.
use axum::{
    routing::{MethodFilter, MethodRouter},
    Router,
};

use crate::{commands, routes, AppState};

/// One method on one path.
#[derive(Debug, Clone, Copy)]
pub struct Route {
    pub path: &'static str,
    pub method: &'static str,
}

/// Every HTTP route is Operator-only (BrowserSession or Operator HMAC).
macro_rules! api_routes {
    ($($path:literal { $($method:ident $handler:path => $purpose:literal),+ $(,)? })*) => {
        pub(crate) fn router() -> Router<AppState> {
            Router::new()
                $(.route($path, MethodRouter::new()$(.on(MethodFilter::$method, $handler))+))*
        }

        /// Every route served by the server; a CLI contract test validates CLI paths against it.
        pub const ROUTES: &[Route] = &[
            $($(Route {
                path: $path,
                method: stringify!($method),
            },)+)*
        ];
    };
}

api_routes! {
    "/healthz" {
        GET routes::health::healthz => "Liveness probe",
    }
    "/api/commands/v1/catalog" {
        GET commands::http::list => "List the documented commands",
    }
    "/api/commands/v1/catalog/:command_id" {
        GET commands::http::describe => "Describe one command contract",
    }
    "/api/commands/v1/invoke" {
        POST commands::http::invoke => "Invoke a command by envelope",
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
        GET routes::dictation::capabilities => "Dictation engines available here",
    }
    "/api/conversations" {
        GET routes::conversations::list_conversations => "List conversations",
        POST routes::conversations::create_conversation => "Create a conversation",
    }
    "/api/sessions" {
        GET routes::sessions::list_sessions => "List chat sessions",
    }
    "/api/agent-sessions" {
        GET routes::sessions::list_agent_sessions => "List agent sessions",
    }
    "/api/sessions/:id" {
        GET routes::sessions::get_session => "Get a session with its messages",
    }
    "/api/sessions/:id/reset" {
        POST routes::sessions::reset_session => "Clear a session's history",
    }
    "/api/sessions/:id/runs" {
        GET routes::runs::list_session_runs => "List a session's runs",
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
        POST routes::images::generate_image => "Generate an image as the calling agent",
    }
    "/api/input-requests" {
        GET routes::input_requests::list_input_requests => "Questions waiting for the user",
    }
    "/api/input-requests/:request_id" {
        POST routes::input_requests::resolve_input_request => "Answer or cancel a waiting question",
    }
    "/api/runs" {
        GET routes::runs::list_runs => "List runs",
        POST routes::runs::create_run => "Start a run",
    }
    "/api/background-runs" {
        GET routes::background_runs::list_background_runs => "List background runs",
        POST routes::background_runs::create_background_run => "Start a background run",
    }
    "/api/runs/:id" {
        GET routes::runs::get_run => "Get a run",
    }
    "/api/runs/:id/summary" {
        POST routes::runs::summarize_run => "Title a completed run",
    }
    "/api/runs/:id/abort" {
        POST routes::runs::abort_run => "Abort a run",
    }
    "/api/runs/:id/steer" {
        POST routes::runs::steer_run => "Steer the active Main run",
    }
    "/api/runs/:id/wait" {
        GET routes::runs::wait_for_run => "Wait for a run to finish",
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
    "/api/system/capabilities" {
        GET routes::capabilities::get_capabilities => "Installed local CLIs and provider connection capabilities",
    }
    "/api/web/launch-tokens" {
        POST routes::browser_sessions::issue => "Issue a one-time launch token for the web workspace",
    }
    "/api/web/launch-tokens/redeem" {
        POST routes::browser_sessions::redeem => "Spend a launch token for the loopback dev gateway's own session",
    }
    "/api/pair/start" {
        POST routes::pair::start => "Start a challenge-bound desktop pairing request",
    }
    "/api/pair/complete" {
        POST routes::pair::complete => "Complete a desktop pairing request and exchange the challenge secret",
    }
    "/api/pair/requests" {
        GET routes::pair::list_requests => "List pending desktop pairing requests",
    }
    "/api/pair/approve" {
        POST routes::pair::approve => "Approve a pending desktop pairing code",
    }
    "/api/pair/deny" {
        POST routes::pair::deny => "Deny a pending desktop pairing code",
    }
    "/api/system/thinking-level" {
        PATCH routes::system::patch_thinking_level => "Set the thinking level",
    }
    "/api/search/:kind" {
        POST routes::search::run => "Run a memory or conversation history search",
    }
    "/api/system/memory-notes" {
        GET routes::system_memory::get_memory_notes => "Workspace MEMORY.md and daily memory notes",
    }
    "/api/system/prompt" {
        GET routes::system_memory::get_system_prompt => "Main's system prompt",
    }
    "/api/system/tools" {
        GET routes::system_memory::get_registered_tools => "Registered agent tools",
    }
    "/api/agents" {
        GET routes::agents::list_agents => "List agents",
        POST routes::agent_team::persist_agent => "Create or update a peer bot",
    }
    "/api/agents/main" {
        GET routes::agents::get_main_agent => "Get primary bot (main)",
        DELETE routes::agents::delete_main_agent => "Reject deleting primary bot (main)",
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
    "/api/attention" {
        GET routes::attention::get_attention => "Unified operator attention inbox across approvals, bots, blockers, routines, and spend",
    }
    "/api/agent-loops" {
        GET routes::agent_loops::list_loops => "List recurring agent loops",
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
        GET routes::agent_loops::list_loop_runs => "List execution history of a recurring agent loop",
    }
    "/api/agents/:id" {
        DELETE routes::agents::delete_agent => "Delete an agent",
    }
    "/api/agents/:id/assign" {
        POST routes::agent_team::assign_agent_work => "Assign work to a peer bot",
    }
    "/api/agents/:id/resume" {
        POST routes::agents::resume_agent => "Resume a paused agent",
    }
    "/api/agents/:id/runtime" {
        GET routes::agents::get_agent_runtime => "Agent runtime state",
    }
    "/api/tasks" {
        GET routes::bot_tasks::list_tasks => "List Kanban board bot tasks",
        POST routes::bot_tasks::create_task => "Create a Kanban board bot task",
    }
    "/api/tasks/:id" {
        GET routes::bot_tasks::get_task => "Get one Kanban board bot task",
        PATCH routes::bot_tasks::update_task => "Update a Kanban board bot task",
        DELETE routes::bot_tasks::delete_task => "Delete a Kanban board bot task",
    }
    "/api/tasks/:id/dispatch" {
        POST routes::bot_tasks::dispatch_task => "Dispatch a Kanban board task to a bot inbox",
    }
    "/api/agents/:id/memory" {
        GET routes::agents::get_agent_memory => "Read a peer bot's seat notes and their versions",
        PUT routes::agents::put_agent_memory => "Save a peer bot's seat notes as a new version",
    }
    "/api/agents/:id/memory/undo" {
        POST routes::agents::undo_agent_memory_route => "Restore a peer bot's previous seat notes as a new version",
    }
    "/api/memory/export" {
        GET routes::memory_export::export => "Export one Memory scope's active records as Markdown",
    }
    "/api/agents/:id/telegram" {
        GET routes::telegram::get_connection => "Read a bot's Telegram connection status",
        PUT routes::telegram::connect => "Connect a bot to Telegram with a BotFather token",
        DELETE routes::telegram::disconnect => "Disconnect a bot from Telegram and remove its token",
    }
    "/api/agents/:id/telegram/pair" {
        POST routes::telegram::regenerate_pairing => "Generate a fresh one-time Telegram pairing code for a bot",
    }
    "/api/channels" {
        GET routes::channels::list => "List outside chats the bots sit in, pending ones first",
    }
    "/api/channels/:id" {
        GET routes::channels::get => "Read one outside chat with its seats",
        PATCH routes::channels::update => "Set an outside chat's state or notes",
    }
    "/api/channels/:id/seats/:bot" {
        PUT routes::channels::put_seat => "Set a seated bot's role in an outside chat",
    }
    "/api/channels/:id/messages" {
        GET routes::channels::messages => "Read an outside chat's recent messages in and out",
    }
    "/api/channel-participants/:platform/:user" {
        PUT routes::channels::put_participant => "Set a person's role on an outside platform",
    }
    "/api/background-processes" {
        GET routes::background_processes::list => "List the background processes the caller sees",
        POST routes::background_processes::start => "Start a background process as the caller",
    }
    "/api/background-processes/:id" {
        GET routes::background_processes::get => "Get a background process",
    }
    "/api/background-processes/:id/logs" {
        GET routes::background_processes::logs => "Read a background process's output",
    }
    "/api/background-processes/:id/wait" {
        POST routes::background_processes::wait => "Wait for a background process's output line or exit",
    }
    "/api/background-processes/:id/stop" {
        POST routes::background_processes::stop => "Stop a background process and its process group",
    }
    "/api/conversations/:id" {
        GET routes::conversations::get_conversation => "Get a conversation",
    }
    "/api/conversations/:id/updates" {
        GET routes::conversations::get_updates => "Read incremental conversation display updates",
    }
    "/api/conversations/:id/events" {
        GET routes::conversations::get_events => "Watch conversation display invalidations",
    }
    "/api/conversations/:id/messages" {
        GET routes::conversations::get_messages => "Read an older conversation display page",
    }
    "/api/conversations/:id/compact" {
        POST routes::conversations::compact_conversation => "Manually compact a conversation",
    }
    "/api/dreams" {
        GET routes::dreams::list => "List a scope's dreams, newest first",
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
    "/api/dreams/journal/:id/undo" {
        POST routes::dreams::undo => "Undo a change the Dreamer applied, as wrong, unclear or not now",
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
    }
    "/api/brain/changes" {
        GET routes::dreams::changes => "List Brain's changelog: what the bots added, edited, retired and deleted",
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
    "/api/config" {
        GET routes::config::get_config => "Read config.toml; an agent gets secrets redacted",
        PATCH routes::config::patch_config => "Merge-patch config.toml; an agent only the keys Main may set",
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
        GET routes::skills::list_skills => "List installed skills",
        POST routes::skills::upsert_skill => "Install or update a skill",
    }
    "/api/skill-catalog" {
        GET routes::skills::skill_catalog => "Skills available to install",
    }
    "/api/skills/:name" {
        DELETE routes::skills::delete_skill => "Remove a skill",
    }
    "/api/mcp/status" {
        GET routes::mcp::get_mcp_status => "MCP server status",
    }
    "/api/spaces" {
        GET routes::spaces::list_spaces => "List installed Spaces, installed and on or not",
    }
    "/api/spaces/catalog" {
        GET routes::spaces::list_space_catalog => "List bundled installable Space packages",
    }
    "/api/spaces/install" {
        POST routes::spaces::install_space => "Install a standalone Space module package from a path or git URL",
    }
    "/api/spaces/:id/toggle" {
        POST routes::spaces::toggle_space => "Switch a Space on or off in config.toml and live runtime",
    }
    "/api/spaces/:id/query" {
        POST routes::spaces::query_space => "Execute a read-only query function on an enabled Space",
    }
    "/api/spaces/:id/uninstall" {
        POST routes::spaces::uninstall_space => "Uninstall a Space that is off, after a backup",
    }
    "/api/spaces/build/repos" {
        GET routes::build_space::list_repos => "List repositories tracked by Space Build",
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
        GET routes::build_space::repo_disk => "Measure a Build project's session worktrees on disk",
    }
    "/api/spaces/build/sessions" {
        GET routes::build_space::list_sessions => "List Build Sessions",
        POST routes::build_space::create_session => "Create a Build Session with branch and conversation",
    }
    "/api/spaces/build/sessions/:id" {
        GET routes::build_space::get_session => "Get Build Session detail, tasks, and peer messages",
        PATCH routes::build_space::update_session => "Update Build Session status, title, or summary",
        DELETE routes::build_space::delete_session => "Delete a Build Session",
    }
    "/api/spaces/build/sessions/:id/pin" {
        PUT routes::build_space::pin_session => "Pin or unpin a Build Session in the sidebar",
    }
    "/api/spaces/build/sessions/:id/git" {
        GET routes::build_space::get_session_git => "Read a Build Session branch's changes, pull request, checks and reviews",
    }
    "/api/spaces/build/sessions/:id/overview" {
        GET routes::build_space::get_session_overview => "Read a Build Session's running tasks, progress and threads",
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
        GET routes::build_space::session_disk => "Measure a Build Session's worktree on disk",
    }
    "/api/spaces/build/sessions/:id/messages" {
        POST routes::build_space::send_session_message => "Send or steer an operator prompt inside a Build Session",
    }
    "/api/spaces/research/projects" {
        GET routes::research_space::list_projects => "List Research projects",
        POST routes::research_space::create_project => "Add a local folder as a Research project",
    }
    "/api/spaces/research/projects/:id" {
        GET routes::research_space::get_project => "Get a Research project with its experiments, runs, and papers",
        PATCH routes::research_space::update_project => "Rename a Research project or change its primary metric",
        DELETE routes::research_space::delete_project => "Remove a Research project without touching its folder",
    }
    "/api/spaces/research/projects/:id/papers" {
        POST routes::research_space::create_paper => "Record a paper for a Research project",
    }
    "/api/spaces/research/papers/:id" {
        DELETE routes::research_space::delete_paper => "Remove a recorded Research paper",
    }
    "/api/spaces/research/experiments" {
        GET routes::research_space::list_experiments => "List Research experiments",
        POST routes::research_space::create_experiment => "Create a Research experiment with its branch and conversation",
    }
    "/api/spaces/research/experiments/:id" {
        GET routes::research_space::get_experiment => "Get a Research experiment with runs, papers, and team messages",
        PATCH routes::research_space::update_experiment => "Update a Research experiment's status, hypothesis, command, or summary",
        DELETE routes::research_space::delete_experiment => "Delete a Research experiment",
    }
    "/api/spaces/research/experiments/:id/messages" {
        POST routes::research_space::send_experiment_message => "Send or steer an operator prompt inside a Research experiment",
    }
    "/api/spaces/research/experiments/:id/runs" {
        POST routes::research_space::create_run => "Record a run of a Research experiment",
    }
    "/api/spaces/research/runs/:id" {
        PATCH routes::research_space::update_run => "Update a recorded Research run",
    }
    "/api/spaces/build/bootstrap-team" {
        POST routes::build_space::bootstrap_team => "Create starter Architect, Builder, and Reviewer bots in SQLite",
    }
    "/api/spaces/office/pages" {
        GET routes::office_space::list_pages => "List Office pages, Trash included",
        POST routes::office_space::create_page => "Create an Office page; a bot writes its own pages in Team",
    }
    "/api/spaces/office/pages/:id" {
        GET routes::office_space::get_page => "Get an Office page with its properties and blocks",
        PATCH routes::office_space::update_page => "Edit an Office page, or move it to or from Trash; a bot edits only its own pages",
        DELETE routes::office_space::delete_page => "Delete an Office page in Trash for good",
    }
    "/api/spaces/office/pages/:id/messages" {
        POST routes::office_space::ask_about_page => "Ask Main about an Office page, or steer its turn",
    }
    "/api/spaces/design/files" {
        GET routes::design_space::list_files => "List Design files",
        POST routes::design_space::register_file => "Register a local folder as a Design file",
    }
    "/api/spaces/design/files/:id" {
        GET routes::design_space::get_file => "Get a Design file with its pages and frames",
        PATCH routes::design_space::update_file => "Rename a Design file",
        DELETE routes::design_space::delete_file => "Remove a Design file without touching its folder",
    }
    "/api/spaces/design/files/:id/frame" {
        GET routes::design_space::get_frame => "Read one listed frame of a Design file",
    }
    "/api/spaces/design/files/:id/messages" {
        POST routes::design_space::send_message => "Send or steer a message to Main on a Design file",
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
        POST routes::version::prepare_handler => "Prepare an idle server for an update",
    }
    "/api/version/cancel" {
        POST routes::version::cancel_handler => "Release update maintenance",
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
