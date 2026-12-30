use std::collections::{HashMap, HashSet};

use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::{
    agent_message_store::AgentMessageState,
    runtime::RunState,
    safety::{AutoPause, ItemHealth, ItemKind},
    system_broker::InputRequest,
};

use super::{
    humanize_agent_name,
    types::{
        ActiveMessageSignal, ActiveRunSignal, AgentActivity, AgentLiveStatus, AgentMood,
        AgentOutcome,
    },
};

/// Derives live working mood, active task, pending inbox count, and auto-pause health
/// for each requested agent id.
pub async fn derive_agent_statuses(
    pool: &SqlitePool,
    auto_pause: &AutoPause,
    pending_input_requests: &[InputRequest],
    agent_ids: &[String],
) -> Result<HashMap<String, AgentLiveStatus>> {
    if agent_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let main_id = rushdino_common::bot_identity::main_id(pool).await?;
    let (health_map, run_rows, msg_rows, completed_run_rows, processed_msg_rows) = tokio::try_join!(
        auto_pause.health_map(ItemKind::Agent),
        async {
            sqlx::query(
                "SELECT id, state, session_id, conversation_id, source, title, active_tool, plan_json \
                 FROM runtime_runs \
                 WHERE state NOT IN ('completed', 'failed', 'aborted') \
                 ORDER BY updated_at DESC",
            )
            .fetch_all(pool)
            .await
            .map_err(rushdino_common::AppError::from)
        },
        async {
            sqlx::query(
                "SELECT from_agent, to_agent, content, state, kind, \
                 reply_to_message_id IS NOT NULL AS is_reply \
                 FROM bot_messages \
                 WHERE state IN ('pending', 'processing') \
                 ORDER BY created_at DESC",
            )
            .fetch_all(pool)
            .await
            .map_err(rushdino_common::AppError::from)
        },
        async {
            sqlx::query(
                "SELECT state, conversation_id, session_id, source, COALESCE(completed_at, updated_at) AS done_at \
                 FROM runtime_runs \
                 WHERE state IN ('completed', 'failed') \
                 ORDER BY done_at DESC LIMIT 200",
            )
            .fetch_all(pool)
            .await
            .map_err(rushdino_common::AppError::from)
        },
        async {
            sqlx::query(
                "SELECT from_agent, to_agent, created_at FROM bot_messages \
                 WHERE state = 'processed' \
                 ORDER BY created_at DESC LIMIT 200",
            )
            .fetch_all(pool)
            .await
            .map_err(rushdino_common::AppError::from)
        },
    )?;

    let mut runs = Vec::with_capacity(run_rows.len());
    for row in run_rows {
        let state_raw: String = row.try_get("state")?;
        let Ok(state) = RunState::parse(&state_raw) else {
            continue;
        };
        runs.push(ActiveRunSignal {
            id: row.try_get("id")?,
            state,
            session_id: row.try_get("session_id")?,
            conversation_id: row.try_get("conversation_id")?,
            source: row.try_get("source")?,
            title: row.try_get("title")?,
            active_tool: row.try_get("active_tool")?,
            current_step: row
                .try_get::<Option<String>, _>("plan_json")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str::<Vec<crate::runtime::RunPlanStep>>(&raw).ok())
                .and_then(|plan| crate::runtime::current_plan_step(&plan).map(str::to_owned)),
        });
    }

    let mut messages = Vec::with_capacity(msg_rows.len());
    for row in msg_rows {
        let state_raw: String = row.try_get("state")?;
        let state = match state_raw.as_str() {
            "pending" => AgentMessageState::Pending,
            "processing" => AgentMessageState::Processing,
            _ => continue,
        };
        messages.push(ActiveMessageSignal {
            from_agent: row.try_get("from_agent")?,
            to_agent: row.try_get("to_agent")?,
            content: row.try_get("content")?,
            state,
            kind: row.try_get("kind")?,
            is_reply: row.try_get("is_reply")?,
        });
    }

    let mut last_completed_map = HashMap::<String, String>::new();
    let mut outcomes = HashMap::<String, Vec<(AgentOutcome, String)>>::new();
    for row in completed_run_rows {
        let state: String = row.try_get("state")?;
        let conv: Option<String> = row.try_get("conversation_id")?;
        let sess: Option<String> = row.try_get("session_id")?;
        let src: Option<String> = row.try_get("source")?;
        let done_at: String = row.try_get("done_at")?;
        let outcome = if state == "failed" {
            AgentOutcome::Failed
        } else {
            AgentOutcome::Success
        };
        for agent_id in agent_ids {
            if !run_matches_agent(
                conv.as_deref(),
                sess.as_deref(),
                src.as_deref(),
                agent_id,
                &main_id,
            ) {
                continue;
            }
            outcomes
                .entry(agent_id.clone())
                .or_default()
                .push((outcome, done_at.clone()));
            if outcome == AgentOutcome::Success && !last_completed_map.contains_key(agent_id) {
                last_completed_map.insert(agent_id.clone(), done_at.clone());
            }
        }
    }
    for row in processed_msg_rows {
        let from_agent: String = row.try_get("from_agent")?;
        let to_agent: String = row.try_get("to_agent")?;
        let created_at: String = row.try_get("created_at")?;
        for agent_id in [&from_agent, &to_agent] {
            if agent_id != "operator" && agent_id != "user" && agent_id != "loop" {
                last_completed_map
                    .entry(agent_id.clone())
                    .and_modify(|existing| {
                        if created_at > *existing {
                            *existing = created_at.clone();
                        }
                    })
                    .or_insert_with(|| created_at.clone());
            }
        }
    }

    // Recipients that cannot take a queued message now: auto-paused bots, and bots waiting on
    // the operator's answer. A sender is not collaborating while its message waits on one.
    let mut unavailable_agents: HashSet<&str> = health_map
        .iter()
        .filter_map(|(id, health)| health.paused().then_some(id.as_str()))
        .collect();
    for agent_id in agent_ids {
        let status = derive_agent_live_status_with_main(
            agent_id,
            health_map.get(agent_id).cloned().unwrap_or_default(),
            &runs,
            &messages,
            pending_input_requests,
            &HashSet::new(),
            &main_id,
        );
        if status.mood == AgentMood::WaitingApproval {
            unavailable_agents.insert(agent_id.as_str());
        }
    }
    let mut statuses = HashMap::with_capacity(agent_ids.len());
    for agent_id in agent_ids {
        let health = health_map.get(agent_id).cloned().unwrap_or_default();
        let mut status = derive_agent_live_status_with_main(
            agent_id,
            health,
            &runs,
            &messages,
            pending_input_requests,
            &unavailable_agents,
            &main_id,
        );
        status.last_completed_at = last_completed_map.remove(agent_id);
        if let Some((outcome, at)) = latest_outcome(outcomes.remove(agent_id).unwrap_or_default()) {
            status.last_outcome = Some(outcome);
            status.last_outcome_at = Some(at);
        }
        statuses.insert(agent_id.clone(), status);
    }
    Ok(statuses)
}

/// The newest of a bot's finished runs and messages, by finish time.
pub(crate) fn latest_outcome(
    finished: Vec<(AgentOutcome, String)>,
) -> Option<(AgentOutcome, String)> {
    finished.into_iter().max_by(|a, b| a.1.cmp(&b.1))
}

#[cfg(test)]
pub(crate) fn derive_agent_live_status(
    agent_id: &str,
    health: ItemHealth,
    runs: &[ActiveRunSignal],
    messages: &[ActiveMessageSignal],
    pending_input_requests: &[InputRequest],
    paused_agents: &HashSet<&str>,
) -> AgentLiveStatus {
    derive_agent_live_status_with_main(
        agent_id,
        health,
        runs,
        messages,
        pending_input_requests,
        paused_agents,
        "main",
    )
}

pub(super) fn derive_agent_live_status_with_main(
    agent_id: &str,
    health: ItemHealth,
    runs: &[ActiveRunSignal],
    messages: &[ActiveMessageSignal],
    pending_input_requests: &[InputRequest],
    paused_agents: &HashSet<&str>,
    main_id: &str,
) -> AgentLiveStatus {
    let mut status = derive_mood(
        agent_id,
        health,
        runs,
        messages,
        pending_input_requests,
        paused_agents,
        main_id,
    );
    let running = runs.iter().find(|run| {
        run.state == RunState::Running
            && run_matches_agent(
                run.conversation_id.as_deref(),
                run.session_id.as_deref(),
                run.source.as_deref(),
                agent_id,
                main_id,
            )
    });
    status.activity = running.map(|run| AgentActivity::from_tool(run.active_tool.as_deref()));
    status.current_step = running.and_then(|run| run.current_step.clone());
    status
}

fn derive_mood(
    agent_id: &str,
    health: ItemHealth,
    runs: &[ActiveRunSignal],
    messages: &[ActiveMessageSignal],
    pending_input_requests: &[InputRequest],
    paused_agents: &HashSet<&str>,
    main_id: &str,
) -> AgentLiveStatus {
    let pending_inbox_count = messages
        .iter()
        .filter(|msg| msg.to_agent == agent_id && msg.state == AgentMessageState::Pending)
        .count();

    let agent_runs: Vec<&ActiveRunSignal> = runs
        .iter()
        .filter(|run| {
            run_matches_agent(
                run.conversation_id.as_deref(),
                run.session_id.as_deref(),
                run.source.as_deref(),
                agent_id,
                main_id,
            )
        })
        .collect();
    let run_ids: HashSet<&str> = agent_runs.iter().map(|run| run.id.as_str()).collect();
    let other_run_ids: HashSet<&str> = runs
        .iter()
        .map(|run| run.id.as_str())
        .filter(|id| !run_ids.contains(id))
        .collect();
    let matching_inputs: Vec<&InputRequest> = pending_input_requests
        .iter()
        .filter(|req| input_request_matches_agent(req, agent_id, &run_ids, &other_run_ids, main_id))
        .collect();
    let pending_approval_count = matching_inputs.len();

    // 1. Blocked: auto-paused or explicit blocked run.
    if health.paused() {
        return AgentLiveStatus {
            mood: AgentMood::Blocked,
            active_task: health
                .paused_reason
                .clone()
                .map(|reason| summarize_task(&reason)),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }
    if let Some(blocked_run) = agent_runs.iter().find(|run| run.state == RunState::Blocked) {
        return AgentLiveStatus {
            mood: AgentMood::Blocked,
            active_task: non_empty_task(&blocked_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }

    // 2. WaitingApproval: pending input/approval requests or run awaiting input/approval.
    if let Some(req) = matching_inputs.first() {
        return AgentLiveStatus {
            mood: AgentMood::WaitingApproval,
            active_task: non_empty_task(&req.payload.spec.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }
    if let Some(awaiting_run) = agent_runs.iter().find(|run| {
        matches!(
            run.state,
            RunState::AwaitingApproval | RunState::AwaitingInput
        )
    }) {
        return AgentLiveStatus {
            mood: AgentMood::WaitingApproval,
            active_task: non_empty_task(&awaiting_run.title),
            pending_inbox_count,
            pending_approval_count: pending_approval_count.max(1),
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }

    // 3. Researching: active run currently using a research/inspection tool.
    if let Some(research_run) = agent_runs.iter().find(|run| {
        run.state == RunState::Running && run.active_tool.as_deref().is_some_and(is_research_tool)
    }) {
        return AgentLiveStatus {
            mood: AgentMood::Researching,
            active_task: non_empty_task(&research_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }

    // 4. Collaborating: active run calling message_agent or active peer message exchange.
    if let Some(collab_run) = agent_runs.iter().find(|run| {
        run.state == RunState::Running
            && run
                .active_tool
                .as_deref()
                .is_some_and(is_collaboration_tool)
    }) {
        return AgentLiveStatus {
            mood: AgentMood::Collaborating,
            active_task: non_empty_task(&collab_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }
    if let Some(collab_msg) = messages
        .iter()
        .find(|msg| is_collaborating_message(agent_id, msg, paused_agents, main_id))
    {
        return AgentLiveStatus {
            mood: AgentMood::Collaborating,
            active_task: non_empty_task(&collab_msg.content),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }

    // 5. Focused: active running/queued run or processing inbox task.
    if let Some(active_run) = agent_runs
        .iter()
        .find(|run| matches!(run.state, RunState::Running | RunState::Queued))
    {
        return AgentLiveStatus {
            mood: AgentMood::Focused,
            active_task: non_empty_task(&active_run.title),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }
    if let Some(processing_msg) = messages
        .iter()
        .find(|msg| msg.to_agent == agent_id && msg.state == AgentMessageState::Processing)
    {
        return AgentLiveStatus {
            mood: AgentMood::Focused,
            active_task: non_empty_task(&processing_msg.content),
            pending_inbox_count,
            pending_approval_count,
            last_completed_at: None,
            health,
            ..Default::default()
        };
    }

    // 6. Idle.
    AgentLiveStatus {
        mood: AgentMood::Idle,
        active_task: None,
        pending_inbox_count,
        pending_approval_count,
        last_completed_at: None,
        health,
        ..Default::default()
    }
}

fn is_research_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "web_search"
            | "web_fetch"
            | "read"
            | "glob"
            | "grep"
            | "skills"
            | "history"
            | "skill_search"
            | "skill_load"
    )
}

fn is_collaboration_tool(tool_name: &str) -> bool {
    matches!(tool_name, "message_bot" | "agent_inbox")
}

fn is_collaborating_message(
    agent_id: &str,
    msg: &ActiveMessageSignal,
    paused_agents: &HashSet<&str>,
    main_id: &str,
) -> bool {
    if msg.to_agent == agent_id && msg.state == AgentMessageState::Processing {
        return matches!(msg.kind.as_str(), "handoff" | "question" | "review_request")
            || (msg.from_agent != main_id
                && !matches!(msg.from_agent.as_str(), "operator" | "main" | "loop"));
    }
    // A bot's own reply is a finished deliverable, and a blocker says it stopped: it is not
    // working while the recipient has yet to read either.
    if msg.from_agent == agent_id
        && !msg.is_reply
        && msg.kind != "blocker"
        && matches!(
            msg.state,
            AgentMessageState::Pending | AgentMessageState::Processing
        )
        && msg.to_agent != "operator"
    {
        return !(msg.state == AgentMessageState::Pending
            && paused_agents.contains(msg.to_agent.as_str()));
    }
    false
}

fn matches_agent_key(value: &str, agent_id: &str) -> bool {
    value == agent_id
        || value == format!("inbox-{agent_id}")
        || value.starts_with(&format!("inbox-{agent_id}@"))
        || value == format!("agent:{agent_id}")
}

fn run_matches_agent(
    conversation_id: Option<&str>,
    session_id: Option<&str>,
    source: Option<&str>,
    agent_id: &str,
    main_id: &str,
) -> bool {
    if agent_id == main_id {
        if source.is_some_and(|s| s.starts_with("agent:") && !matches_agent_key(s, main_id))
            || conversation_id
                .is_some_and(|s| s.starts_with("inbox-") && !matches_agent_key(s, main_id))
        {
            return false;
        }
        let is_main_conv = conversation_id.is_some_and(|val| {
            val == rushdino_common::models::DESKTOP_CONVERSATION_ID
                || matches_agent_key(val, agent_id)
        });
        let is_main_src = source.is_some_and(|val| {
            matches!(val, "desktop" | "session" | "main") || matches_agent_key(val, agent_id)
        });
        let is_main_sess = session_id.is_some_and(|val| {
            val == rushdino_common::models::DESKTOP_CONVERSATION_ID
                || matches_agent_key(val, agent_id)
        });
        return is_main_conv || is_main_src || is_main_sess;
    }
    conversation_id.is_some_and(|val| matches_agent_key(val, agent_id))
        || session_id.is_some_and(|val| matches_agent_key(val, agent_id))
        || source.is_some_and(|val| matches_agent_key(val, agent_id))
}

fn input_request_matches_agent(
    req: &InputRequest,
    agent_id: &str,
    agent_run_ids: &HashSet<&str>,
    other_run_ids: &HashSet<&str>,
    main_id: &str,
) -> bool {
    if let Some(owner) = req.agent_id.as_deref().filter(|id| !id.is_empty()) {
        return owner == agent_id;
    }
    let humanized = if agent_id == main_id {
        "Main".to_owned()
    } else {
        humanize_agent_name(agent_id)
    };
    if matches_agent_key(&req.conversation_id, agent_id)
        || matches_agent_key(&req.session_id, agent_id)
        || req
            .run_id
            .as_deref()
            .is_some_and(|run_id| agent_run_ids.contains(run_id))
        || req.payload.spec.title == format!("{humanized} needs your approval")
        || req.payload.spec.title == format!("{humanized} wants to run a risky command")
    {
        return true;
    }
    if agent_id == main_id {
        let is_peer_title = (req.payload.spec.title.ends_with(" needs your approval")
            || req
                .payload
                .spec
                .title
                .ends_with(" wants to run a risky command"))
            && !req.payload.spec.title.starts_with(&format!("{humanized} "));
        let on_desktop = req.conversation_id == rushdino_common::models::DESKTOP_CONVERSATION_ID
            || req.session_id == rushdino_common::models::DESKTOP_CONVERSATION_ID;
        // A teammate's question asked from its inbox run lands on the desktop chat too, but it
        // is that teammate waiting, not Main.
        let from_other_run = req
            .run_id
            .as_deref()
            .is_some_and(|run_id| other_run_ids.contains(run_id));
        return on_desktop && !is_peer_title && !from_other_run;
    }
    false
}

fn non_empty_task(raw: &str) -> Option<String> {
    let summarized = summarize_task(raw);
    (!summarized.is_empty()).then_some(summarized)
}

fn summarize_task(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short = collapsed.chars().take(120).collect::<String>();
    if collapsed.chars().count() > 120 {
        short.push_str("...");
    }
    short
}
