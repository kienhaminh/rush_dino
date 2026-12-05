//! Every route the server serves, one line per method with what it is for.
use axum::{
    routing::{MethodFilter, MethodRouter},
    Router,
};

use crate::{routes, AppState};

/// One method on one path.
#[derive(Debug, Clone, Copy)]
pub struct Route {
    pub path: &'static str,
    pub method: &'static str,
    pub body_schema: Option<fn() -> serde_json::Value>,
}

macro_rules! route_body_schema {
    () => {
        None
    };
    ($body:ty) => {
        Some(|| {
            serde_json::to_value(schemars::schema_for!($body))
                .expect("route request body schema should serialize")
        })
    };
}

/// Every HTTP route is Operator-only (Operator HMAC).
macro_rules! api_routes {
    (
        $($path:literal { $($method:ident $handler:path $([body $body:ty])? => $purpose:literal),+ $(,)? })*
        $(space $space_id:literal {
            $($spath:literal { $($smethod:ident $shandler:path $([body $sbody:ty])? => $spurpose:literal),+ $(,)? })*
        })*
    ) => {
        pub(crate) fn router(state: AppState) -> Router<AppState> {
            let mut app = Router::new()
                $(.route($path, MethodRouter::new()$(.on(MethodFilter::$method, $handler))+))*;
            $(
                let space_router = Router::new()
                    $(.route($spath, MethodRouter::new()$(.on(MethodFilter::$smethod, $shandler))+))*
                    .route_layer(axum::middleware::from_fn_with_state(
                        (state.clone(), $space_id),
                        crate::spaces::require_space_enabled_middleware,
                    ));
                app = app.merge(space_router);
            )*
            app
        }

        /// Every route served by the server; a CLI contract test validates CLI paths and bodies against it.
        pub const ROUTES: &[Route] = &[
            $($(Route {
                path: $path,
                method: stringify!($method),
                body_schema: route_body_schema!($($body)?),
            },)+)*
            $($($(Route {
                path: $spath,
                method: stringify!($smethod),
                body_schema: route_body_schema!($($sbody)?),
            },)+)*)*
        ];
    };
}

api_routes! {
    "/healthz" {
        GET routes::system::healthz => "Liveness probe",
    }
    "/api/chat" {
        POST routes::chat::chat => "Send a chat message to Main and wait for the reply",
    }
    "/api/ws/dictation" {
        GET routes::dictation::socket => "Dictation WebSocket",
    }
    "/api/dictation/capabilities" {
        GET routes::dictation::capabilities => "Dictation engines available here",
    }
    "/api/conversations" {
        GET routes::conversations::list_conversations => "List conversations",
        POST routes::conversations::create_conversation => "Create a conversation",
    }
    "/api/sessions" {
        GET routes::runs::list_sessions => "List chat sessions",
    }
    "/api/sessions/:id" {
        GET routes::runs::get_session => "Get a session with its messages",
    }
    "/api/sessions/:id/reset" {
        POST routes::runs::reset_session [body crate::routes::common::EmptyBody] => "Clear a session's history",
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
        GET routes::metrics::get_prompt_cache => "Prompt cache metrics",
    }
    "/api/metrics/compare" {
        GET routes::metrics::compare => "Compare metrics between periods",
    }
    "/api/metrics/bottlenecks" {
        GET routes::metrics::bottlenecks => "Slowest tools and steps",
    }
    "/api/images" {
        POST routes::agents::generate_image [body rushdino_agent::images::ImageRequest] => "Generate an image as the calling agent",
    }
    "/api/input-requests" {
        GET routes::input_requests::list_input_requests => "Questions waiting for the user",
    }
    "/api/input-requests/:request_id" {
        POST routes::input_requests::resolve_input_request => "Answer or cancel a waiting question",
    }
    "/api/runs" {
        GET routes::runs::list_runs => "List runs",
        POST routes::runs::create_run [body crate::routes::runs::CreateRunRequest] => "Start a run",
    }
    "/api/background-runs" {
        GET routes::runs::list_background_runs => "List background runs",
    }
    "/api/runs/:id" {
        GET routes::runs::get_run => "Get a run",
    }
    "/api/runs/:id/abort" {
        POST routes::runs::abort_run [body crate::routes::common::EmptyBody] => "Abort a run",
    }
    "/api/runs/:id/steer" {
        POST routes::runs::steer_run [body crate::routes::runs::SteerRunRequest] => "Steer the active Main run",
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
        GET routes::system::get_capabilities => "Installed local CLIs and provider connection capabilities",
    }
    "/api/pair/start" {
        POST routes::pair::start [body crate::routes::pair::StartPairRequest] => "Start a challenge-bound desktop pairing request",
    }
    "/api/pair/complete" {
        POST routes::pair::complete [body crate::routes::pair::CompletePairRequest] => "Complete a desktop pairing request and exchange the challenge secret",
    }
    "/api/pair/requests" {
        GET routes::pair::list_requests => "List pending desktop pairing requests",
    }
    "/api/pair/approve" {
        POST routes::pair::approve [body crate::routes::pair::PairCodeRequest] => "Approve a pending desktop pairing code",
    }
    "/api/pair/deny" {
        POST routes::pair::deny [body crate::routes::pair::PairCodeRequest] => "Deny a pending desktop pairing code",
    }
    "/api/system/thinking-level" {
        PATCH routes::system::patch_thinking_level => "Set the thinking level",
    }
    "/api/search/:kind" {
        POST routes::conversations::run_search [body crate::routes::conversations::SearchRequest] => "Run a memory or conversation history search",
    }
    "/api/system/prompt" {
        GET routes::system::get_system_prompt => "Main's system prompt",
    }
    "/api/system/tools" {
        GET routes::system::get_registered_tools => "Registered agent tools",
    }
    "/api/agents" {
        GET routes::agents::list_agents => "List agents",
        POST routes::agents::persist_agent [body rushdino_agent::PersistTeammateInput] => "Create or update a peer bot",
    }
    "/api/agents/main" {
        GET routes::agents::get_main_agent => "Get primary bot (main)",
        DELETE routes::agents::delete_main_agent => "Reject deleting primary bot (main)",
    }
    "/api/team-activity" {
        GET routes::team_activity::list_team_activity => "List agent team messages",
    }
    "/api/attention" {
        GET routes::system::get_attention => "Unified operator attention inbox across questions, bots, blockers, routines, and spend",
    }
    "/api/agent-loops" {
        GET routes::agent_loops::list_loops => "List recurring agent loops",
        POST routes::agent_loops::create_loop [body crate::routes::agent_loops::CreateAgentLoopBody] => "Create a recurring agent loop",
    }
    "/api/agent-loops/:id" {
        GET routes::agent_loops::get_loop => "Get a recurring agent loop",
        PATCH routes::agent_loops::update_loop [body crate::routes::agent_loops::UpdateAgentLoopBody] => "Update a recurring agent loop",
        DELETE routes::agent_loops::delete_loop => "Delete a recurring agent loop",
    }
    "/api/agent-loops/:id/run" {
        POST routes::agent_loops::run_loop [body crate::routes::common::EmptyBody] => "Trigger a recurring agent loop immediately",
    }
    "/api/agent-loops/:id/runs" {
        GET routes::agent_loops::list_loop_runs => "List execution history of a recurring agent loop",
    }
    "/api/event-triggers" {
        GET routes::event_triggers::list_triggers => "List event triggers",
        POST routes::event_triggers::create_trigger [body rushdino_agent::CreateEventTriggerInput] => "Create an event trigger",
    }
    "/api/event-triggers/:id" {
        PATCH routes::event_triggers::update_trigger [body rushdino_agent::UpdateEventTriggerInput] => "Update an event trigger",
        DELETE routes::event_triggers::delete_trigger => "Delete an event trigger",
    }
    "/api/event-triggers/:id/fire" {
        POST routes::event_triggers::fire_trigger [body rushdino_agent::FireEventTriggerInput] => "Fire an event trigger and wake the target bot if actionable",
    }
    "/api/event-triggers/:id/deliveries" {
        GET routes::event_triggers::list_deliveries => "List recent deliveries for an event trigger",
    }
    "/api/agents/:id" {
        GET routes::agents::get_agent => "Get a single agent",
        PATCH routes::agents::update_agent [body crate::routes::agents::UpdateAgentRequest] => "Update an existing agent",
        DELETE routes::agents::delete_agent => "Delete an agent",
    }
    "/api/agents/:id/assign" {
        POST routes::agents::assign_agent_work [body crate::routes::agents::AssignWorkRequest] => "Assign work to a peer bot",
    }
    "/api/agents/:id/resume" {
        POST routes::agents::resume_agent => "Resume a paused agent",
    }
    "/api/agents/:id/runtime" {
        GET routes::agents::get_agent_runtime => "Agent runtime state",
    }
    "/api/agents/:id/team" {
        PUT routes::agents::set_agent_team [body crate::routes::agents::SetAgentTeamRequest] => "Set whom a bot reports to and whether it pulls its next task by itself",
    }
    "/api/tasks" {
        GET routes::bot_tasks::list_tasks => "List Kanban board bot tasks",
        POST routes::bot_tasks::create_task [body rushdino_agent::CreateBotTaskInput] => "Create a Kanban board bot task",
    }
    "/api/tasks/:id" {
        GET routes::bot_tasks::get_task => "Get one Kanban board bot task",
        PATCH routes::bot_tasks::update_task [body rushdino_agent::UpdateBotTaskInput] => "Update a Kanban board bot task",
        DELETE routes::bot_tasks::delete_task => "Delete a Kanban board bot task",
    }
    "/api/tasks/:id/notes" {
        GET routes::bot_tasks::list_notes => "List notes left on a board task",
        POST routes::bot_tasks::add_note [body crate::routes::bot_tasks::AddNoteRequest] => "Leave a note on a board task without interrupting its bot",
    }
    "/api/tasks/:id/dispatch" {
        POST routes::bot_tasks::dispatch_task [body crate::routes::bot_tasks::DispatchTaskRequest] => "Dispatch a Kanban board task to a bot inbox",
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
        PATCH routes::channels::update [body crate::routes::channels::UpdateChannelRequest] => "Set an outside chat's state or notes",
    }
    "/api/channels/:id/messages" {
        GET routes::channels::messages => "Read an outside chat's recent messages in and out",
    }
    "/api/channels/:id/activity" {
        GET routes::channels::activity => "Read what the bots did in an outside chat, newest first",
    }
    "/api/channels/:id/tasks" {
        GET routes::channels::tasks => "Read board tasks started from an outside chat and what from it needs the operator",
    }
    "/api/channels/:id/people" {
        GET routes::channels::people => "Read who wrote in an outside chat, and the operator, with platform roles",
    }
    "/api/background-processes" {
        GET routes::background_processes::list => "List the background processes the caller sees",
        POST routes::background_processes::start [body rushdino_agent::engine_background_processes::StartProcess] => "Start a background process as the caller",
    }
    "/api/background-processes/:id" {
        GET routes::background_processes::get => "Get a background process",
    }
    "/api/background-processes/:id/logs" {
        GET routes::background_processes::logs => "Read a background process's output",
    }
    "/api/background-processes/:id/wait" {
        POST routes::background_processes::wait [body rushdino_agent::background_processes::WaitQuery] => "Wait for a background process's output line or exit",
    }
    "/api/background-processes/:id/stop" {
        POST routes::background_processes::stop [body crate::routes::common::EmptyBody] => "Stop a background process and its process group",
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
    "/api/dreams/journal" {
        GET routes::dreams::journal => "List a scope's journal of dream changes, newest first",
    }
    "/api/dreams/journal/:id/undo" {
        POST routes::dreams::undo => "Undo a change the Dreamer applied, as wrong, unclear or not now",
    }
    "/api/dreams/records" {
        GET routes::dreams::records => "List a scope's derived Memory records and Guidance items",
    }
    "/api/dreams/sim" {
        GET routes::dreams::list_sim => "List Self-Improvement Memory (SIM) ledger entries",
    }
    "/api/dreams/skill-proposals" {
        GET routes::dreams::list_skill_proposals => "List Dreamer skill and SOP proposals",
    }
    "/api/dreams/skill-proposals/:id/decide" {
        POST routes::dreams::decide_skill_proposal => "Record an acknowledgement or dismissal for a skill proposal",
    }
    "/api/dreams/skill-proposals/:id/apply" {
        POST routes::dreams::apply_skill_proposal => "Apply a skill proposal to its installed SKILL.md",
    }
    "/api/dreams/health" {
        GET routes::dreams::health_digest => "Get Dreamer health digest and judge calibration status",
    }
    "/api/dreams/learning-agenda" {
        GET routes::dreams::list_learning_agenda => "List gap-driven Learning Agenda items",
        POST routes::dreams::enqueue_learning_agenda [body rushdino_agent::dreaming::research::NewAgendaItemInput] => "Enqueue a Learning Agenda item for quarantined web research",
    }
    "/api/dreams/learning-agenda/:id/dismiss" {
        POST routes::dreams::dismiss_learning_agenda => "Dismiss a queued Learning Agenda item",
    }
    "/api/dreams/research-briefs" {
        GET routes::dreams::list_research_briefs => "List third_party Research Briefs",
    }
    "/api/dreams/:id" {
        GET routes::dreams::get => "Read one dream",
    }
    "/api/pinned-instructions" {
        GET routes::dreams::list_pinned_instructions => "List the user's active pinned instructions",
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
        GET routes::config::get_config => "Read config.toml",
        PATCH routes::config::patch_config [body crate::routes::config::ConfigPatchBody] => "Merge-patch config.toml",
    }
    "/api/credentials" {
        GET routes::config::get_credentials => "Read credentials, masked",
        PATCH routes::config::patch_credentials [body crate::routes::config::ConfigPatchBody] => "Merge-patch credentials.toml",
    }
    "/api/profiles" {
        GET routes::providers::list_profiles => "List provider profiles",
        POST routes::providers::create_profile [body crate::routes::providers::CreateProfileBody] => "Create a provider profile",
    }
    "/api/skills" {
        GET routes::skills::list_skills => "List installed skills",
        POST routes::skills::upsert_skill [body crate::routes::skills::UpsertSkillRequest] => "Install or update a skill",
    }
    "/api/skill-catalog" {
        GET routes::skills::skill_catalog => "Skills available to install",
    }
    "/api/skills/:name" {
        DELETE routes::skills::delete_skill => "Remove a skill",
    }
    "/api/mcp/status" {
        GET routes::system::get_mcp_status => "MCP server status",
    }
    "/api/spaces" {
        GET routes::spaces::list_spaces => "List installed Spaces, installed and on or not",
    }
    "/api/spaces/catalog" {
        GET routes::spaces::list_space_catalog => "List bundled installable Space packages",
    }
    "/api/spaces/install" {
        POST routes::spaces::install_space [body crate::routes::spaces::InstallSpaceRequest] => "Install a standalone Space module package from a path or git URL",
    }
    "/api/spaces/:id/toggle" {
        POST routes::spaces::toggle_space [body crate::routes::spaces::ToggleSpaceRequest] => "Switch a Space on or off in config.toml and live runtime",
    }
    "/api/spaces/:id/query" {
        POST routes::spaces::query_space => "Execute a read-only query function on an enabled Space",
    }
    "/api/spaces/:id/uninstall" {
        POST routes::spaces::uninstall_space_route [body crate::routes::common::EmptyBody] => "Uninstall a Space that is off, after a backup",
    }
    "/api/profiles/:id" {
        PUT routes::providers::update_profile [body crate::routes::providers::UpdateProfileBody] => "Update a provider profile",
        DELETE routes::providers::delete_profile => "Delete a provider profile",
    }
    "/api/providers/:profile_id/models" {
        GET routes::providers::list_provider_models => "List a provider's models",
    }
    "/api/providers/usage" {
        GET routes::metrics::get_usage => "Read provider subscription usage",
    }
    "/api/providers/clis" {
        GET routes::providers::list_cli_providers => "Inspect auto-detected local provider CLIs",
    }
    "/api/providers/clis/refresh" {
        POST routes::providers::refresh_cli_providers => "Re-probe local provider CLIs and refresh their subscription quotas",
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
        POST routes::providers::openrouter_oauth::connect_start => "Start connecting OpenRouter",
    }
    "/api/providers/openrouter/connect/complete" {
        POST routes::providers::openrouter_oauth::connect_complete => "Finish connecting OpenRouter",
    }
    "/api/version/status" {
        GET routes::version::status_handler => "Read current update settings, staged binary, receipts, and repair state",
    }
    "/api/version/mode" {
        PATCH routes::version::set_mode_handler [body crate::routes::version::UpdateModeRequest] => "Persist automatic update mode while preserving any pinned version hold",
    }
    "/api/version/check" {
        POST routes::version::check_handler [body crate::routes::common::EmptyBody] => "Check GitHub releases and stage a newer update if available",
    }
    "/api/version/retry" {
        POST routes::version::retry_handler [body crate::routes::common::EmptyBody] => "Clear a recorded update failure and queue an apply request",
    }
    "/api/version/readiness" {
        GET routes::version::readiness_handler => "Check whether the server is idle before update preflight",
    }
    "/api/version/prepare" {
        POST routes::version::prepare_handler [body crate::routes::common::EmptyBody] => "Prepare an idle server for an update",
    }
    "/api/version/cancel" {
        POST routes::version::cancel_handler [body crate::routes::common::EmptyBody] => "Release update maintenance",
    }
    "/api/version/upgrade" {
        POST routes::version::trigger_upgrade [body crate::routes::common::EmptyBody] => "Upgrade to the newest release",
    }
    space "build" {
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
        "/api/spaces/build/sessions" {
            GET routes::build_space::list_sessions => "List Build Sessions",
            POST routes::build_space::create_session => "Create a Build Session with branch and conversation",
        }
        "/api/spaces/build/sessions/:id" {
            GET routes::build_space::get_session => "Get Build Session detail, tasks, and peer messages",
            PATCH routes::build_space::update_session [body crate::spaces::build::UpdateSessionRequest] => "Update Build Session status, title, or summary",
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
    }
    space "research" {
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
            POST routes::research_space::create_paper [body crate::spaces::research::CreatePaperRequest] => "Record a paper for a Research project",
        }
        "/api/spaces/research/experiments" {
            GET routes::research_space::list_experiments => "List Research experiments",
            POST routes::research_space::create_experiment => "Create a Research experiment with its branch and conversation",
        }
        "/api/spaces/research/experiments/:id" {
            GET routes::research_space::get_experiment => "Get a Research experiment with runs, papers, and team messages",
            PATCH routes::research_space::update_experiment [body crate::spaces::research::UpdateExperimentRequest] => "Update a Research experiment's status, hypothesis, command, or summary",
            DELETE routes::research_space::delete_experiment => "Delete a Research experiment",
        }
        "/api/spaces/research/experiments/:id/messages" {
            POST routes::research_space::send_experiment_message => "Send or steer an operator prompt inside a Research experiment",
        }
        "/api/spaces/research/experiments/:id/runs" {
            POST routes::research_space::create_run [body crate::spaces::research::RunInput] => "Record a run of a Research experiment",
        }
        "/api/spaces/research/runs/:id" {
            PATCH routes::research_space::update_run [body crate::spaces::research::RunInput] => "Update a recorded Research run",
        }
    }
    space "office" {
        "/api/spaces/office/pages" {
            GET routes::office_space::list_pages => "List Office pages, Trash included",
            POST routes::office_space::create_page [body crate::spaces::office::NewPage] => "Create an Office page",
        }
        "/api/spaces/office/pages/:id" {
            GET routes::office_space::get_page => "Get an Office page with its properties and blocks",
            PATCH routes::office_space::update_page [body crate::spaces::office::PagePatch] => "Edit an Office page, or move it to or from Trash",
            DELETE routes::office_space::delete_page => "Delete an Office page in Trash for good",
        }
        "/api/spaces/office/pages/:id/messages" {
            POST routes::office_space::ask_about_page => "Ask Main about an Office page, or steer its turn",
        }
    }
    space "design" {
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
    }
}
