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
    ) => {
        pub(crate) fn router() -> Router<AppState> {
            Router::new()
                $(.route($path, MethodRouter::new()$(.on(MethodFilter::$method, $handler))+))*
        }

        /// Every route served by the server; a CLI contract test validates CLI paths and bodies against it.
        pub const ROUTES: &[Route] = &[
            $($(Route {
                path: $path,
                method: stringify!($method),
                body_schema: route_body_schema!($($body)?),
            },)+)*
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
    "/api/ws/client-gateway" {
        GET routes::client_gateway::socket => "Desktop client WSS/RPC gateway",
    }
    "/api/dictation/capabilities" {
        GET routes::dictation::capabilities => "Dictation engines available here",
    }
    "/api/context-hub/status" {
        GET routes::context_hub::status => "Inspect Context Hub storage and queues",
    }
    "/api/spaces/:id/knowledge/verify" {
        POST routes::knowledge::verify [body crate::routes::knowledge::ReviewRequest] => "Record operator verification of an exact revision",
    }
    "/api/spaces/:id/knowledge/reindex" {
        POST routes::knowledge::reindex => "Capture the next batch of legacy Knowledge pages",
    }
    "/api/context-hub/sources" {
        POST routes::context_hub::start [body crate::context_hub::StartRequest] => "Start or resume a Context Hub source",
    }
    "/api/context-hub/sources/:id" {
        GET routes::context_hub::metadata => "Get Context Hub source metadata",
    }
    "/api/context-hub/sources/:id/pieces/:offset" {
        PUT routes::context_hub::write_piece => "Write a Context Hub source piece",
        GET routes::context_hub::read_piece => "Read a Context Hub source piece",
    }
    "/api/context-hub/sources/:id/finish" {
        POST routes::context_hub::finish => "Verify and finish a Context Hub source",
    }
    "/api/conversations" {
        GET routes::conversations::list_conversations => "List conversations",
        POST routes::conversations::create_conversation => "Create a conversation",
    }
    "/api/sessions" {
        GET routes::runs::list_sessions => "List chat sessions",
    }
    "/api/sessions/export" {
        GET routes::runs::export_sessions => "Download chats as JSON Lines, one conversation per line",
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
    "/api/security/log" {
        GET routes::security::log => "Read the security log, newest first",
    }
    "/api/security/egress" {
        GET routes::security::egress => "List the network hosts bots' commands reached",
    }
    "/api/security/verify" {
        GET routes::security::verify => "Check that no row of the security log was changed or removed",
    }
    "/api/security/grants" {
        GET routes::security::grants => "List the folders and hosts the sandbox lets bots reach beyond their turn's own",
        DELETE routes::security::revoke_grant => "Remove a folder or host a bot was granted",
    }
    "/api/security/checkpoints" {
        GET routes::security::checkpoints => "List the snapshots taken before bots' runs changed a repository",
    }
    "/api/security/checkpoints/:id/restore" {
        POST routes::security::restore_checkpoint [body crate::routes::common::EmptyBody] => "Put a repository's files back as they were before a bot's run",
    }
    "/api/metrics" {
        GET routes::metrics::get_metrics => "Usage and cost metrics",
    }
    "/api/metrics/dreaming" {
        GET routes::metrics::get_dreaming => "Dream learning outcomes and cost",
    }
    "/api/metrics/dreaming/proposals" {
        GET routes::metrics::dreaming_proposals => "Page through Dream proposal history",
    }
    "/api/metrics/dreaming/proposals/:id" {
        GET routes::metrics::dreaming_proposal => "Read a Dream proposal and its history",
    }
    "/api/metrics/tasks" {
        GET routes::metrics::recent_tasks => "Recent wake-to-idle tasks for one bot",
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
    "/api/input-requests/:request_id/claim" {
        POST routes::input_requests::claim_input_request => "Claim a waiting computer request",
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
    "/api/devices/register" {
        POST routes::devices::register_with_code [body crate::routes::devices::RegisterWithCodeRequest] => "Register a desktop's device key with a one-time connect code",
    }
    "/api/devices" {
        GET routes::devices::list => "List the desktops registered with their own key",
        POST routes::devices::register [body crate::routes::devices::RegisterDeviceRequest] => "Register a device key for the signed-in operator",
    }
    "/api/devices/connect-codes" {
        POST routes::devices::create_connect_code [body crate::routes::common::EmptyBody] => "Make a one-time connect code for one more desktop",
    }
    "/api/devices/:id" {
        PATCH routes::devices::rename [body crate::routes::devices::RenameDeviceRequest] => "Rename a registered desktop",
    }
    "/api/devices/:id/revoke" {
        POST routes::devices::revoke [body crate::routes::common::EmptyBody] => "Revoke a desktop's key",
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
    "/api/agents/:id/service-identities" {
        GET routes::agents::list_service_identities => "List the service identities of this bot account",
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
    "/api/event-triggers/:id/test" {
        POST routes::event_triggers::test_trigger [body rushdino_agent::TestEventTriggerInput] => "Check a trigger's condition against its latest events without waking the bot",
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
    "/api/tasks/retention" {
        GET routes::bot_tasks::retention => "View server task retention policy",
        PUT routes::bot_tasks::set_retention [body rushdino_agent::task_retention::Policy] => "Change server task retention policy",
    }
    "/api/tasks/:id/keep" {
        PUT routes::bot_tasks::keep [body crate::routes::bot_tasks::KeepRequest] => "Protect a task from cleanup",
    }
    "/api/tasks/:id/evidence" {
        POST routes::bot_tasks::link_evidence [body crate::routes::bot_tasks::LinkEvidence] => "Attach an evidence URL to a task",
    }
    "/api/tasks/pull-requests" {
        GET routes::task_github::statuses => "Statuses of the GitHub pull requests linked to tasks, as of the last refresh",
    }
    "/api/tasks/:id/pull-request" {
        GET routes::task_github::inspect => "Inspect a linked GitHub pull request: status, description, checks, reviews, comments and files",
    }
    "/api/tasks/:id/pull-request/merge" {
        POST routes::task_github::merge [body crate::routes::task_github::MergeRequest] => "Merge a reviewed GitHub pull request at the approved SHA",
    }
    "/api/tasks/:id/pull-request/review" {
        POST routes::task_github::review [body crate::routes::task_github::ReviewRequest] => "Approve, request changes on or review a linked GitHub pull request at the reviewed SHA",
    }
    "/api/tasks/:id/pull-request/comment" {
        POST routes::task_github::comment [body crate::routes::task_github::CommentRequest] => "Comment on a linked GitHub pull request",
    }
    "/api/tasks/:id/pull-request/ready" {
        POST routes::task_github::ready [body crate::routes::task_github::ReadyRequest] => "Mark a linked draft GitHub pull request ready for review",
    }
    "/api/tasks/:id/pull-request/update-branch" {
        POST routes::task_github::update_branch [body crate::routes::task_github::UpdateBranchRequest] => "Update a linked GitHub pull request's branch with its base, if it still ends at the seen SHA",
    }
    "/api/tasks/board-grants" {
        GET routes::bot_tasks::list_board_grants => "Inspect temporary board grants",
        POST routes::bot_tasks::create_board_grant [body crate::routes::bot_tasks::CreateBoardGrantRequest] => "Grant temporary board access",
    }
    "/api/tasks/board-grants/:id" {
        DELETE routes::bot_tasks::revoke_board_grant => "Revoke temporary board access",
    }
    "/api/tasks/:id" {
        GET routes::bot_tasks::get_task => "Get one Kanban board bot task",
        PATCH routes::bot_tasks::update_task [body rushdino_agent::UpdateBotTaskInput] => "Update a Kanban board bot task",
        DELETE routes::bot_tasks::delete_task => "Delete a Kanban board bot task",
    }
    "/api/tasks/:id/completed" {
        DELETE routes::bot_tasks::delete_completed_task => "Delete a board task only if it is still done",
    }
    "/api/tasks/:id/notes" {
        GET routes::bot_tasks::list_notes => "List notes left on a board task",
        POST routes::bot_tasks::add_note [body crate::routes::bot_tasks::AddNoteRequest] => "Leave a note on a board task without interrupting its bot",
    }
    "/api/tasks/:id/dispatch" {
        POST routes::bot_tasks::dispatch_task [body crate::routes::bot_tasks::DispatchTaskRequest] => "Dispatch a Kanban board task to a bot inbox",
    }
    "/api/groups" {
        GET routes::groups::list => "List group chats",
        POST routes::groups::create [body rushdino_agent::groups::CreateGroup] => "Create a group chat",
    }
    "/api/groups/:id" {
        GET routes::groups::get => "Read group messages and linked work",
        PATCH routes::groups::update [body rushdino_agent::groups::UpdateGroup] => "Edit group settings and membership",
    }
    "/api/groups/:id/messages" {
        POST routes::groups::post [body rushdino_agent::groups::PostMessage] => "Post a group message or reply",
    }
    "/api/groups/:id/tasks" {
        POST routes::groups::create_task [body crate::routes::groups::TaskRequest] => "Add a group task to Kanban",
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
    "/api/channels/:id/memory" {
        GET routes::channels::memory => "Read the memory an outside chat's bots keep: its headline and items",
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
        POST routes::dreams::enqueue_learning_agenda [body rushdino_dreaming::research::NewAgendaItemInput] => "Enqueue a Learning Agenda item for quarantined web research",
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
    "/api/config/reload" {
        POST routes::config::reload_config [body crate::routes::common::EmptyBody] => "Read config.toml and credentials.toml again after an edit outside the server",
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
    "/api/skills/sync" {
        POST routes::skills::sync_skills => "Sync shipped skills from the remote catalog",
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
    "/api/mcp/presets" {
        GET routes::connectors::presets => "Ready-made connectors (Gmail, Google Drive)",
    }
    "/api/mcp/servers" {
        POST routes::connectors::add [body crate::mcp_connectors::NewConnector] => "Add a connector (an MCP server)",
    }
    "/api/mcp/servers/:name" {
        PATCH routes::connectors::update [body crate::mcp_connectors::ConnectorPatch] => "Change a connector's address or scopes",
        DELETE routes::connectors::remove => "Remove a connector and revoke its sign-in",
    }
    "/api/mcp/servers/:name/oauth-client" {
        PUT routes::connectors::set_client [body crate::mcp_connectors::ClientInput] => "Save the OAuth client for a connector's authorization server",
    }
    "/api/mcp/servers/:name/sign-in" {
        POST routes::connectors::sign_in [body crate::routes::connectors::SignInRequest] => "Start signing in to a connector",
    }
    "/api/mcp/servers/:name/sign-in/complete" {
        POST routes::connectors::complete_sign_in [body crate::routes::connectors::CompleteSignInRequest] => "Finish a connector sign-in with the browser's redirect URL",
    }
    "/api/mcp/servers/:name/sign-out" {
        POST routes::connectors::sign_out [body crate::routes::common::EmptyBody] => "Sign out of a connector and revoke its sign-in",
    }
    "/api/github/account" {
        GET routes::github_account::account => "The GitHub account this server acts as",
    }
    "/api/github/sign-in" {
        POST routes::github_account::sign_in [body crate::routes::common::EmptyBody] => "Sign this server's machine in to GitHub with a one-time code",
        DELETE routes::github_account::cancel_sign_in => "Stop a GitHub sign-in that waits for its code",
    }
    "/api/mcp/servers/:name/tools-reviewed" {
        POST routes::connectors::tools_reviewed [body crate::routes::common::EmptyBody] => "Mark a connector's changed tools reviewed",
    }
    "/api/context-handoffs" {
        GET routes::context_handoffs::list => "List handoffs visible in a Space",
        POST routes::context_handoffs::write [body crate::routes::context_handoffs::HandoffRequest] => "Leave context for a recipient",
    }
    "/api/context-handoffs/:id" {
        GET routes::context_handoffs::history => "Inspect handoff revisions",
    }
    "/api/spaces/:id/knowledge/reference" {
        GET crate::knowledge_bundle::reader::reference => "Open a relative link from an exact Knowledge revision",
    }
    "/api/spaces/:id/knowledge/releases" {
        GET crate::knowledge_bundle::list => "List pinned Knowledge releases",
    }
    "/api/spaces/:id/knowledge/releases/selection" {
        POST crate::knowledge_bundle::selection::select [body crate::knowledge_bundle::selection::Change] => "Select a Knowledge release for new Space turns",
    }
    "/api/spaces/:id/knowledge/releases/:release/download" {
        GET crate::knowledge_bundle::download => "Download a fixed OKF release",
    }
    "/api/knowledge/shared" {
        GET routes::knowledge::list_shared => "Find shared Knowledge",
        POST routes::knowledge::share [body crate::routes::knowledge::ShareRequest] => "Share a pinned Knowledge revision",
        DELETE routes::knowledge::unshare => "Withdraw a Knowledge share",
    }
    "/api/knowledge/promotions/:id/apply" {
        POST routes::knowledge_promotions::apply => "Apply a reviewed promotion",
    }
    "/api/knowledge/promotions/:id/undo" {
        POST routes::knowledge_promotions::undo [body crate::routes::knowledge_promotions::RejectRequest] => "Undo a Memory promotion",
    }
    "/api/context-hub/policies" {
        GET routes::context_policies::list => "List approved policy bindings",
        POST routes::context_policies::activate [body crate::routes::context_policies::Activation] => "Activate a pinned Knowledge policy for a scope",
    }
    "/api/context-hub/policies/:id" {
        DELETE routes::context_policies::revoke => "Revoke a policy binding",
    }
    "/api/context-hub/source-grants" {
        POST routes::context_policies::grant [body crate::routes::context_policies::Grant] => "Grant scoped access to an immutable source",
    }
    "/api/context-hub/source-grants/:id" {
        DELETE routes::context_policies::revoke_grant => "Revoke a scoped source grant",
    }
    "/api/spaces/:id/knowledge" {
        GET routes::knowledge::list => "Find Knowledge pages in a Space",
    }
    "/api/spaces/:id/knowledge/save" {
        POST routes::knowledge::save [body crate::routes::knowledge::SaveRequest] => "Write a Knowledge page against its parent revision",
    }
    "/api/spaces/:id/knowledge/open" {
        GET routes::knowledge::open => "Open a Knowledge page revision",
    }
    "/api/knowledge/promotions" {
        GET routes::knowledge_promotions::list => "List proposed Memory promotions",
    }
    "/api/knowledge/promotions/:id/reject" {
        POST routes::knowledge_promotions::reject [body crate::routes::knowledge_promotions::RejectRequest] => "Reject a Memory promotion",
    }
    "/api/spaces" {
        GET routes::spaces::list_spaces => "List Spaces",
    }
    "/api/uploads" {
        POST routes::uploads::start [body crate::uploads::StartUploadRequest] => "Start sending files from a desktop to a chat's uploads folder, a Space or a state import",
    }
    "/api/state" {
        GET routes::state::status => "Whether an import waits for a restart, and what the last one did",
    }
    "/api/state/inventory" {
        POST routes::state::inventory [body crate::routes::state::InventoryRequest] => "List temporary path fingerprints for a merge",
    }
    "/api/state/exports" {
        POST routes::state::start_export [body crate::routes::state::ExportRequest] => "Start writing an encrypted bundle of this server's state",
    }
    "/api/state/exports/:id" {
        GET routes::state::get_job => "Status of an export or import",
        DELETE routes::state::delete_export => "Delete an export's bundle once it was sent on",
    }
    "/api/state/exports/:id/download" {
        GET routes::state::download_export => "Download an export's bundle",
    }
    "/api/state/imports" {
        POST routes::state::start_import [body crate::routes::state::ImportRequest] => "Check and stage an uploaded bundle; the server restarts to replace its state with it",
    }
    "/api/state/imports/:id" {
        GET routes::state::get_job => "Status of an import",
    }
    "/api/state/apply" {
        POST routes::state::apply [body crate::routes::common::EmptyBody] => "Restart to apply an import or undo the CLI staged",
    }
    "/api/state/linked-spaces" {
        GET routes::state::linked_spaces => "Linked Spaces an export would clone, copy or leave out",
    }
    "/api/state/hand-over" {
        POST routes::state::hand_over [body crate::routes::state::HandOverRequest] => "Finish handing this server's work over: complete once the target took it, or resume it here",
    }
    "/api/uploads/:id" {
        DELETE routes::uploads::cancel => "Cancel an upload and drop what arrived",
    }
    "/api/uploads/:id/files/:index/:offset" {
        PUT routes::uploads::write_piece => "Send one piece of an uploaded file",
    }
    "/api/uploads/:id/finish" {
        POST routes::uploads::finish => "Put an upload's files in place once every piece arrived",
    }
    "/api/spaces/personal" {
        PUT routes::spaces::personal_space => "Ensure the personal Space",
    }
    "/api/spaces/:id" {
        GET routes::spaces::get_space => "Get a Space",
    }
    "/api/spaces/:id/local-jobs" {
        POST crate::spaces::local_jobs::handle [body crate::spaces::local_jobs::Request] => "Operate a local Space job",
    }
    "/api/spaces/:id/local" {
        POST routes::spaces::local [body crate::spaces::hybrid::LocalRequest] => "Link or sync local Space metadata",
    }
    "/api/spaces/:id/tree" {
        GET routes::spaces::tree => "List a Space's folders and files with their kinds",
    }
    "/api/spaces/:id/files/open" {
        POST routes::spaces::open_file [body crate::routes::spaces::PathRequest] => "Open a file's team chat, with its tasks and team posts",
    }
    "/api/spaces/:id/files/detail" {
        GET routes::spaces::file_detail => "Read an opened file's team chat, tasks and team posts",
    }
    "/api/spaces/:id/files/messages" {
        POST routes::spaces::send_message [body crate::spaces::FileMessageRequest] => "Send or steer a message to Main on one file of a Space",
    }
    "/api/spaces/:id/presence" {
        GET routes::spaces::presence => "List the bots working on a Space's files now",
    }
    "/api/spaces/:id/cursors" {
        GET routes::spaces::cursors => "List each bot's cursor in an opened file: where its latest tool calls work",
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
    "/api/providers/clis/:cli/install" {
        POST routes::providers::cli_setup::install => "Install a coding agent CLI on the server's machine with its vendor's install script",
    }
    "/api/providers/clis/:cli/sign-in" {
        POST routes::providers::cli_setup::sign_in => "Start a coding agent CLI's sign-in on the server's machine and read the page to open",
    }
    "/api/providers/clis/setup/:id" {
        GET routes::providers::cli_setup::session => "Read how a CLI install or sign-in is going",
        DELETE routes::providers::cli_setup::cancel => "Stop a CLI install or sign-in",
    }
    "/api/providers/clis/setup/:id/code" {
        POST routes::providers::cli_setup::send_code [body crate::cli_setup::SendCodeBody] => "Pass the code a sign-in page showed to the CLI waiting for it",
    }
    "/api/providers/subscriptions/:kind/profile" {
        POST routes::providers::subscription_oauth::ensure_subscription_profile => "Find or create the server subscription profile for sign-in",
    }
    "/api/providers/subscriptions/:kind/accounts/start" {
        POST routes::providers::subscription_oauth::start_add_account [body routes::providers::subscription_oauth::AddAccount] => "Start sign-in for a new named subscription without replacing another account",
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
    "/api/version/deploy" {
        POST routes::version::deploy_handler [body crate::routes::version::DeployRequest] => "Ask the configured host to update an idle server",
    }
    "/api/version/upgrade" {
        POST routes::version::trigger_upgrade [body crate::routes::common::EmptyBody] => "Upgrade to the newest release",
    }
    "/api/evals/suites" {
        GET routes::evals::list_suites => "List imported golden eval suites",
    }
    "/api/evals/suites/import" {
        POST routes::evals::import_suite [body crate::eval_tuning_service::ImportSuiteRequest] => "Import and validate a TOML, JSON, or YAML eval suite",
    }
    "/api/evals/suites/:id" {
        DELETE routes::evals::delete_suite => "Delete an imported eval suite",
    }
    "/api/evals/templates" {
        GET routes::evals::list_templates => "List built-in starter eval suite templates",
    }
    "/api/evals/models" {
        GET routes::evals::list_models => "List selectable eval execution, judge, and optimizer models with per-1M pricing",
    }
    "/api/evals/estimate" {
        POST routes::evals::estimate_run [body crate::eval_tuning_service::EstimateEvalRunRequest] => "Estimate baseline and hill-climb USD and token cost before running",
    }
    "/api/evals/runs" {
        GET routes::evals::list_runs => "List hill-climb eval runs",
        POST routes::evals::start_run [body crate::eval_tuning_service::StartEvalRunRequest] => "Start an isolated hill-climb evaluation run",
    }
    "/api/evals/runs/:id" {
        GET routes::evals::get_run_detail => "Inspect a hill-climb run and its iteration trajectory",
    }
    "/api/evals/runs/:id/stop" {
        POST routes::evals::stop_run [body crate::routes::common::EmptyBody] => "Cancel a running hill-climb evaluation",
    }
    "/api/evals/runs/:id/apply" {
        POST routes::evals::apply_run [body crate::eval_tuning_service::ApplyEvalRunRequest] => "Apply a tuned prompt, rules, or skill candidate to the live bot with rollback snapshot",
    }
    "/api/evals/versions" {
        GET routes::evals::list_versions => "List applied eval tuning versions eligible for rollback",
    }
    "/api/evals/versions/:id/rollback" {
        POST routes::evals::rollback_version [body crate::routes::common::EmptyBody] => "Roll back an applied eval tuning version",
    }
    "/api/evals/bundles/:id/rollback" {
        POST routes::evals::rollback_bundle [body crate::routes::common::EmptyBody] => "Roll back an entire applied eval change bundle",
    }
}
