//! Per-bot boards on top of `bot_tasks`: what a bot reads at the start of a turn (its current
//! task, notes others left on its tasks, what is next, and what the rest of the team is doing),
//! the brief a board task is handed over with, overlap flags, and the step that settles a
//! finished task and hands the bot its next one.

use std::{collections::HashSet, fmt::Write as _, sync::Arc};

use sqlx::SqlitePool;

use rushdino_common::Result;

use crate::{
    agent_manager::MAIN_BOT_ID,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    bot_tasks::{BotTask, BotTaskStatus, BotTaskStore, TurnTaskOutcome},
    team_hierarchy::{HierarchyStore, Org, MAX_AUTOPULL_STREAK},
};

/// Lines of other bots' work shown at the start of a turn.
const TEAM_NOW_LINES: usize = 15;
/// Backlog items shown as "up next".
const UP_NEXT: usize = 3;

/// The message a board task is handed to its bot with.
pub fn task_brief(task: &BotTask) -> String {
    let mut prompt = format!("[Board task: {}]\nTask ID: {}", task.title, task.id);
    if !task.areas.is_empty() {
        let _ = write!(prompt, "\nAreas: {}", task.areas.join(", "));
    }
    if !task.description.trim().is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(task.description.trim());
    }
    if let Some(proof) = task
        .expected_proof
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        prompt.push_str("\n\nExpected proof: ");
        prompt.push_str(proof);
    }
    prompt.push_str(
        "\n\nWhen you finish, mark this task yourself with `team_tasks` action `complete` \
         (status `done`, or `review` / `blocked` with a short reason) and a one-line result note.",
    );
    prompt
}

/// One line for a task held by someone: `dev: in progress "Title" [areas]`.
fn task_line(task: &BotTask) -> String {
    let who = task.assigned_agent.as_deref().unwrap_or("unassigned");
    let status = match task.status {
        BotTaskStatus::InProgress => "in progress",
        BotTaskStatus::Review => "in review",
        BotTaskStatus::Blocked => "blocked",
        BotTaskStatus::Backlog => "backlog",
        BotTaskStatus::Done => "done",
    };
    let mut line = format!("- {who}: {status} \"{}\" (task {})", task.title, task.id);
    if !task.areas.is_empty() {
        let _ = write!(line, " [{}]", task.areas.join(", "));
    }
    line
}

/// Who is doing what right now, other than `me`, and requests waiting between bots.
pub async fn team_now_lines(
    tasks: &BotTaskStore,
    messages: &AgentMessageStore,
    me: Option<&str>,
) -> Result<Vec<String>> {
    let mut lines: Vec<String> = tasks
        .active()
        .await?
        .iter()
        .filter(|t| t.assigned_agent.as_deref() != me)
        .map(task_line)
        .collect();
    let mut waiting = messages
        .list_page(40, None, None, Some(AgentMessageState::Pending), None)
        .await?;
    waiting.extend(
        messages
            .list_page(20, None, None, Some(AgentMessageState::Processing), None)
            .await?,
    );
    for msg in waiting.iter().filter(|m| is_bot_to_bot(m)) {
        let verb = if msg.state == AgentMessageState::Processing {
            "working on"
        } else {
            "waiting"
        };
        lines.push(format!(
            "- {} → {} ({}, {verb}): {}",
            msg.from_agent,
            msg.to_agent,
            msg.kind,
            crate::engine::bootstrap::title_from(&msg.content)
        ));
    }
    lines.truncate(TEAM_NOW_LINES);
    Ok(lines)
}

fn is_bot_to_bot(msg: &AgentMessage) -> bool {
    msg.reply_to_message_id.is_none()
        && msg.loop_id.is_none()
        && msg.from_agent != crate::team_ops::OPERATOR_ID
        && crate::channel_turn::channel_of_sender(&msg.from_agent).is_none()
}

/// The board block added to a bot's turn input: its current task, notes others left on its
/// tasks since its last turn (marked seen here), what is next, and what the team is doing.
/// Notes are read only here, at the start of a turn, so a manager's edit never reaches into a
/// turn that is already running.
pub async fn board_context(
    pool: Arc<SqlitePool>,
    messages: &AgentMessageStore,
    agent: &str,
    message_id: &str,
) -> Result<Option<String>> {
    let tasks = BotTaskStore::new(pool.clone());
    let org = HierarchyStore::new(pool).org().await?;
    let mut out = String::new();

    let current = tasks.by_message(message_id).await?;
    let notes = tasks.take_unseen_notes(agent).await?;
    let board = tasks.board_for(&[agent.to_owned()], None).await?;
    let up_next: Vec<&BotTask> = board
        .iter()
        .filter(|t| t.status == BotTaskStatus::Backlog)
        .take(UP_NEXT)
        .collect();
    let held: Vec<&BotTask> = board
        .iter()
        .filter(|t| {
            t.status != BotTaskStatus::Backlog && current.as_ref().is_none_or(|c| c.id != t.id)
        })
        .collect();

    if current.is_some() || !notes.is_empty() || !up_next.is_empty() || !held.is_empty() {
        out.push_str("## Your Board\n\n");
        let manager = org.manager_of(agent).unwrap_or(MAIN_BOT_ID);
        let _ = writeln!(out, "You report to {manager}.");
        if let Some(task) = &current {
            let _ = writeln!(
                out,
                "This turn is board task \"{}\" (task {}). Mark it with `team_tasks` `complete` when you finish.",
                task.title, task.id
            );
        }
        if !notes.is_empty() {
            out.push_str("\nNotes left on your tasks since your last turn:\n");
            for (note, title) in &notes {
                let _ = writeln!(out, "- on \"{title}\", {}: {}", note.author, note.body);
            }
        }
        if !held.is_empty() {
            out.push_str("\nAlso on your board:\n");
            for task in &held {
                let _ = writeln!(out, "{}", task_line(task));
            }
        }
        if !up_next.is_empty() {
            out.push_str(
                "\nUp next (handed to you automatically after you mark the current task done):\n",
            );
            for task in &up_next {
                let _ = writeln!(
                    out,
                    "- \"{}\" ({}, task {})",
                    task.title,
                    task.priority.as_str(),
                    task.id
                );
            }
        }
    }

    let team = team_now_lines(&tasks, messages, Some(agent)).await?;
    if !team.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(
            "## Team Now\n\nWhat other bots are doing. If your work touches theirs, message them \
             with `message_agent` to agree who does what before you overlap.\n",
        );
        for line in team {
            let _ = writeln!(out, "{line}");
        }
    }
    Ok((!out.trim().is_empty()).then(|| out.trim_end().to_owned()))
}

/// Flags active tasks that look like the same work as `task`: a note on both tasks, and a
/// message to the nearest manager of both bots so it can split or merge the work. Each pair is
/// flagged once. Returns the overlapping tasks.
pub async fn flag_overlaps(
    pool: Arc<SqlitePool>,
    messages: &AgentMessageStore,
    task: &BotTask,
) -> Result<Vec<BotTask>> {
    let tasks = BotTaskStore::new(pool.clone());
    let Some(mine) = task.assigned_agent.clone() else {
        return Ok(Vec::new());
    };
    let overlaps = tasks.overlaps_for(task).await?;
    if overlaps.is_empty() {
        return Ok(overlaps);
    }
    let org = HierarchyStore::new(pool).org().await?;
    let flagged: HashSet<String> = tasks
        .notes(&task.id)
        .await?
        .into_iter()
        .filter(|n| n.author == "system")
        .map(|n| n.body)
        .collect();
    for other in &overlaps {
        let other_bot = other.assigned_agent.clone().unwrap_or_default();
        let marker = format!("may overlap with task {}", other.id);
        if flagged.iter().any(|b| b.contains(&marker)) {
            continue;
        }
        tasks
            .add_note(
                &task.id,
                "system",
                &format!(
                    "This task {marker} (\"{}\", held by {other_bot}). Agree with {other_bot} who does what.",
                    other.title
                ),
            )
            .await?;
        tasks
            .add_note(
                &other.id,
                "system",
                &format!(
                    "This task may overlap with task {} (\"{}\", started by {mine}). Agree with {mine} who does what.",
                    task.id, task.title
                ),
            )
            .await?;
        notify_manager_of_overlap(&org, messages, task, other).await?;
    }
    Ok(overlaps)
}

async fn notify_manager_of_overlap(
    org: &Org,
    messages: &AgentMessageStore,
    a: &BotTask,
    b: &BotTask,
) -> Result<()> {
    let (Some(bot_a), Some(bot_b)) = (a.assigned_agent.as_deref(), b.assigned_agent.as_deref())
    else {
        return Ok(());
    };
    let manager = org.common_manager(bot_a, bot_b);
    if manager == bot_a || manager == bot_b {
        return Ok(());
    }
    messages
        .send_structured(SendMessageOptions {
            from: bot_a.to_owned(),
            to: manager,
            content: format!(
                "Possible overlap on the team board: {bot_a} started \"{}\" (task {}) while {bot_b} holds \
                 \"{}\" (task {}). Both bots were told. If they should not both do this, split or \
                 reassign the work with `team_tasks` (`split`, `update`, `add_note`).",
                a.title, a.id, b.title, b.id
            ),
            state: AgentMessageState::Pending,
            kind: Some("question".to_owned()),
            hop_count: Some(0),
            ..Default::default()
        })
        .await?;
    Ok(())
}

/// A soft warning when `agent` writes a file inside a work area another bot's in-progress task
/// holds: it names the bot and task so the two can agree, and never blocks the write.
pub async fn area_warning(pool: Arc<SqlitePool>, agent: &str, path: &str) -> Option<String> {
    let active = BotTaskStore::new(pool).active().await.ok()?;
    let hits: Vec<String> = active
        .iter()
        .filter(|t| t.status == BotTaskStatus::InProgress)
        .filter(|t| t.assigned_agent.as_deref().is_some_and(|b| b != agent))
        .filter(|t| t.areas.iter().any(|area| path_in_area(path, area)))
        .map(|t| {
            format!(
                "{} is working on \"{}\" (task {})",
                t.assigned_agent.as_deref().unwrap_or_default(),
                t.title,
                t.id
            )
        })
        .collect();
    (!hits.is_empty()).then(|| {
        format!(
            "Heads-up: this file is in an area another bot holds: {}. Message them with \
             `message_agent` to agree who changes what.",
            hits.join("; ")
        )
    })
}

/// True when `path` sits inside `area` (an area such as `crates/desktop` or `src/auth`).
pub fn path_in_area(path: &str, area: &str) -> bool {
    let area = area.trim().trim_matches('/').to_ascii_lowercase();
    if area.is_empty() || !area.contains('/') && !area.contains('.') && area.len() < 3 {
        return false;
    }
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let path = path.trim_start_matches("./");
    format!("/{path}/").contains(&format!("/{area}/"))
}

/// What happened after a bot's turn on a board task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterTurn {
    /// The turn carried no board task.
    NoTask,
    /// The task was settled and nothing new was handed over.
    Settled(TurnTaskOutcome),
    /// The bot marked its task done and was handed the next task on its board.
    Pulled { next: BotTask, message_id: String },
}

/// Settles the task behind a finished turn and, when the bot marked it done itself, hands it
/// the next backlog task on its own board. Pulling stops when the bot already holds another task
/// in progress, its auto-pull is paused, or it has pulled [`MAX_AUTOPULL_STREAK`] tasks in a row
/// with nobody touching its board.
pub async fn settle_and_pull(
    pool: Arc<SqlitePool>,
    messages: &AgentMessageStore,
    agent: &str,
    message: &AgentMessage,
) -> Result<AfterTurn> {
    let tasks = BotTaskStore::new(pool.clone());
    let Some(outcome) = tasks.finish_turn(&message.id).await? else {
        return Ok(AfterTurn::NoTask);
    };
    if !matches!(outcome, TurnTaskOutcome::Done(_)) {
        return Ok(AfterTurn::Settled(outcome));
    }
    let hierarchy = HierarchyStore::new(pool.clone());
    if hierarchy.autopull_paused(agent).await? || tasks.in_progress_count(agent).await? > 0 {
        return Ok(AfterTurn::Settled(outcome));
    }
    let Some(next) = tasks.next_backlog_for(agent).await? else {
        return Ok(AfterTurn::Settled(outcome));
    };
    if hierarchy.autopull_streak(agent).await? >= MAX_AUTOPULL_STREAK {
        let already = tasks
            .notes(&next.id)
            .await?
            .iter()
            .any(|n| n.author == "system" && n.body.starts_with("Auto-pull paused"));
        if !already {
            tasks
                .add_note(
                    &next.id,
                    "system",
                    &format!(
                        "Auto-pull paused: {agent} finished {MAX_AUTOPULL_STREAK} tasks in a row on its own. \
                         Dispatch this task or edit the board to let it continue."
                    ),
                )
                .await?;
        }
        return Ok(AfterTurn::Settled(outcome));
    }
    let org = hierarchy.org().await?;
    let from = org.manager_of(agent).unwrap_or(MAIN_BOT_ID).to_owned();
    let sent = messages
        .send_structured(SendMessageOptions {
            from,
            to: agent.to_owned(),
            content: task_brief(&next),
            state: AgentMessageState::Pending,
            kind: Some("request".to_owned()),
            expected_proof: next.expected_proof.clone(),
            mission_id: message.mission_id.clone(),
            root_chat_conversation_id: message.root_chat_conversation_id.clone(),
            root_run_id: message.root_run_id.clone(),
            hop_count: Some(0),
            ..Default::default()
        })
        .await?;
    let next = tasks.mark_dispatched(&next.id, agent, &sent.id).await?;
    hierarchy.bump_autopull_streak(agent).await?;
    if let Err(error) = flag_overlaps(pool, messages, &next).await {
        tracing::warn!(%agent, task = %next.id, %error, "overlap check failed after auto-pull");
    }
    Ok(AfterTurn::Pulled {
        next,
        message_id: sent.id,
    })
}

#[cfg(test)]
#[path = "team_board_tests.rs"]
mod tests;
