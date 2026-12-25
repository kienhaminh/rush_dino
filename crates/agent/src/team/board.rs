//! Board task handoff, manager notes, on-demand team status and task completion.
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    sync::Arc,
};

use sqlx::SqlitePool;

use rushdino_common::{chat_prompt, Result};

use crate::{
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    bot_tasks::{BotTask, BotTaskStatus, BotTaskStore, TurnTaskOutcome},
    team_hierarchy::{HierarchyStore, Org, MAX_AUTOPULL_STREAK},
};

/// Maximum lines returned by team_now.
const TEAM_NOW_LINES: usize = 15;

/// System sender used to wake a bot for a Kanban board task without pretending to be the operator.
pub const BOARD_SENDER: &str = "system:board";

pub(crate) fn review_request(id: &str) -> String {
    format!(chat_prompt!(teamwork.completion_review), id = id)
}

/// Include the review in the existing private handoff, never in an outside reply.
pub(crate) async fn completion_review(
    pool: Arc<SqlitePool>,
    message_id: &str,
    agent: &str,
    recipient: &str,
) -> Result<Option<String>> {
    let id: Option<String> = sqlx::query_scalar(
        "SELECT t.id FROM bot_tasks t JOIN bot_task_confirmations c ON c.task_id=t.id
         WHERE t.last_message_id=? AND t.assigned_agent=? AND t.status='completed' AND c.confirmed_at IS NULL",
    ).bind(message_id).bind(agent).fetch_optional(pool.as_ref()).await?;
    let Some(id) = id else { return Ok(None) };
    let org = HierarchyStore::new(pool).org().await?;
    Ok((org.manager_of(agent) == Some(recipient)).then(|| review_request(&id)))
}

/// The message a board task is handed to its bot with.
pub fn task_brief(task: &BotTask) -> String {
    task_brief_for_card(task, false)
}

/// The message a board task is handed to its bot with, omitting the `team_tasks complete`
/// footer for group cards (which carry `group_chat complete_task` instructions instead).
pub fn task_brief_for_card(task: &BotTask, is_group_card: bool) -> String {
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
    if !is_group_card {
        prompt.push_str(
            "\n\nIf questions or blockers come up, post a comment on this card (`team_tasks` action `add_note`) \
             tagging `@<bot>` to work through it with teammates first; only tag `@operator` when teammates \
             cannot resolve it or user input is required. \
             When you finish, mark this task yourself using its completion action (default: `team_tasks` action `complete`) \
             with a one-line result note, what you tested in `checked`, and evidence links when available.",
        );
    }
    prompt
}

/// One line for a task held by someone: `dev: in progress "Title" [areas]`.
fn task_line(task: &BotTask) -> String {
    let who = task.assigned_agent.as_deref().unwrap_or("unassigned");
    let status = match task.status {
        BotTaskStatus::InProgress => "in progress",
        BotTaskStatus::NeedsYou => "needs you",
        BotTaskStatus::Todo => "to do",
        BotTaskStatus::Completed => "completed",
    };
    let mut line = format!("- {who}: {status} \"{}\" (task {})", task.title, task.id);
    if !task.areas.is_empty() {
        let _ = write!(line, " [{}]", task.areas.join(", "));
    }
    line
}

/// Who is doing what right now, and requests waiting between bots.
pub async fn team_now_lines(
    tasks: &BotTaskStore,
    messages: &AgentMessageStore,
) -> Result<Vec<String>> {
    let mut lines: Vec<String> = tasks
        .active()
        .await?
        .iter()
        .filter(|t| t.assigned_agent.is_some())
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

/// Only a task delivery consumes its manager notes. Other work is discoverable
/// via team_tasks and never gets appended to private chats or channel replies.
pub async fn board_context(
    pool: Arc<SqlitePool>,
    agent: &str,
    message_id: &str,
) -> Result<Option<String>> {
    let tasks = BotTaskStore::new(pool.clone());
    let Some(current) = tasks.by_message(message_id).await? else {
        return Ok(None);
    };
    if current.assigned_agent.as_deref() != Some(agent) {
        return Ok(None);
    }
    let org = HierarchyStore::new(pool).org().await?;
    let manager = org.manager_of(agent).unwrap_or(org.main_id());
    let mut out = format!(chat_prompt!(teamwork.manager), manager = manager);
    for note in tasks.take_unseen_notes(agent, &current.id).await? {
        let _ = write!(out, "\n- {}: {}", note.author, note.body);
    }
    Ok(Some(out))
}

/// Flags active tasks that look like the same work as `task`: a note on both tasks, and a
/// message to the nearest manager of both bots so it can split or merge the work. Each pair is
/// flagged once. Cards that one bot made for others are its own plan: it reads the overlap in the
/// returned tasks, and nobody else is asked about it.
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
    let slugs = slugs(messages.pool()).await?;
    let slug = |id: &str| slugs.get(id).cloned().unwrap_or_else(|| id.to_owned());
    let mine = slug(&mine);
    for other in &overlaps {
        if other.created_by == task.created_by && task.created_by != crate::team_ops::OPERATOR_ID {
            continue;
        }
        let other_bot = slug(other.assigned_agent.as_deref().unwrap_or_default());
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
        notify_manager_of_overlap(&org, messages, (task, &mine), (other, &other_bot)).await?;
    }
    Ok(overlaps)
}

/// How bots name each other, by bot id.
async fn slugs(pool: &SqlitePool) -> Result<HashMap<String, String>> {
    Ok(
        sqlx::query_as("SELECT id, slug FROM bots WHERE COALESCE(slug,'')<>''")
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect(),
    )
}

async fn notify_manager_of_overlap(
    org: &Org,
    messages: &AgentMessageStore,
    (a, slug_a): (&BotTask, &str),
    (b, slug_b): (&BotTask, &str),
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
                "Possible overlap on the team board: {slug_a} started \"{}\" (task {}) while {slug_b} holds \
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
    let from = org.manager_of(agent).unwrap_or(org.main_id()).to_owned();
    let sent = messages
        .send_board_task(
            &next.id,
            SendMessageOptions {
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
            },
        )
        .await?;
    let next = tasks
        .get(&next.id)
        .await?
        .ok_or_else(|| rushdino_common::AppError::NotFound("dispatched task was removed".into()))?;
    hierarchy.bump_autopull_streak(agent).await?;
    if let Err(error) = flag_overlaps(pool, messages, &next).await {
        tracing::warn!(%agent, task = %next.id, %error, "overlap check failed after auto-pull");
    }
    Ok(AfterTurn::Pulled {
        next,
        message_id: sent.id,
    })
}

/// Resolves `@mentions` in a board task comment into canonical targets (`"operator"` or `bot.id`),
/// preserving first-seen order without duplicates.
pub async fn parse_comment_mentions(pool: &SqlitePool, body: &str) -> Result<Vec<String>> {
    use sqlx::Row as _;

    let tokens: Vec<&str> = body
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '@'))
        .filter_map(|word| word.strip_prefix('@'))
        .filter(|name| !name.is_empty())
        .collect();
    if tokens.is_empty() {
        return Ok(Vec::new());
    }

    let bots = sqlx::query("SELECT id, slug, COALESCE(display_name, '') AS display_name FROM bots")
        .fetch_all(pool)
        .await?;

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for token in tokens {
        let canonical = if token.eq_ignore_ascii_case("you")
            || token.eq_ignore_ascii_case("operator")
            || token.eq_ignore_ascii_case("user")
        {
            Some("operator".to_owned())
        } else {
            bots.iter().find_map(|row| {
                let id: String = row.get("id");
                let slug: String = row.get("slug");
                let display_name: String = row.get("display_name");
                let first_name = display_name
                    .split(|c: char| c.is_whitespace() || c == '·')
                    .next()
                    .unwrap_or("")
                    .trim();
                (token.eq_ignore_ascii_case(&id)
                    || (!slug.is_empty() && token.eq_ignore_ascii_case(&slug))
                    || (!first_name.is_empty() && token.eq_ignore_ascii_case(first_name)))
                .then_some(id)
            })
        };
        if let Some(target) = canonical {
            if seen.insert(target.clone()) {
                out.push(target);
            }
        }
    }
    Ok(out)
}

/// Computes which bots (if any) a board comment should wake via `system:board`, and whether an
/// operator comment should automatically reopen a `needs_you` task back to `in_progress`.
pub fn resolve_comment_wake_targets(
    task: &BotTask,
    author: &str,
    mentions: &[String],
    parent_author: Option<&str>,
) -> (Vec<String>, bool) {
    let is_operator = author == "operator" || author == "user";
    let needs_reopen_status = matches!(task.status, BotTaskStatus::NeedsYou);
    let assignee = task
        .assigned_agent
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());

    let mentioned_bots: Vec<String> = mentions
        .iter()
        .filter(|m| m.as_str() != "operator" && m.as_str() != author)
        .cloned()
        .collect();

    if !mentioned_bots.is_empty() {
        let should_reopen = is_operator
            && needs_reopen_status
            && assignee.is_some_and(|owner| mentioned_bots.iter().any(|m| m == owner));
        return (mentioned_bots, should_reopen);
    }

    if mentions.iter().any(|m| m == "operator") {
        return (Vec::new(), false);
    }

    if let Some(parent) = parent_author {
        if parent != "operator" && parent != "user" && parent != "system" && parent != author {
            let should_reopen = is_operator && needs_reopen_status && assignee == Some(parent);
            return (vec![parent.to_owned()], should_reopen);
        }
    }

    if is_operator {
        if let Some(owner) = assignee {
            return (vec![owner.to_owned()], needs_reopen_status);
        }
    }

    (Vec::new(), false)
}

/// The `system:board` wake prompt of a new board comment for `target`: the bot whose card it is
/// goes on with the card, any other bot only answers.
pub async fn comment_wake_brief(
    pool: &SqlitePool,
    task: &BotTask,
    target: &str,
    author_label: &str,
    comment_body: &str,
) -> Result<String> {
    let holder = task.assigned_agent.as_deref() == Some(target);
    let at_work = holder
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM agent_messages WHERE id=? AND to_agent=? \
             AND state='processing')",
        )
        .bind(&task.last_message_id)
        .bind(target)
        .fetch_one(pool)
        .await?;
    let card = if at_work {
        "Another turn of yours is working on this card right now: answer here and leave the work to it."
    } else if holder {
        "Update or complete the task when done."
    } else {
        "The card is not yours, so leave its work to the bot that holds it."
    };
    Ok(format!(
        "[Board comment on: {}]\nTask ID: {}\nFrom: {}\n\n{}\n\n\
         Check this board task and its comments with `team_tasks` (action `get`). \
         If the comment asks something of you, or you know better, reply on the task with `team_tasks` \
         action `add_note`; if it only informs you, no reply is needed. A tagged `@<bot>` is woken, so tag \
         a teammate only to discuss or resolve something, and `@operator` only if the team cannot \
         resolve it or needs the user's decision. {card}",
        task.title,
        task.id,
        author_label,
        comment_body.trim(),
    ))
}

#[cfg(test)]
#[path = "board_tests.rs"]
mod tests;

#[cfg(test)]
mod group_card_brief_tests {
    use super::*;
    use crate::bot_tasks::{BotTaskPriority, BotTaskStatus};

    #[test]
    fn task_brief_for_card_omits_team_tasks_complete_footer_on_group_cards() {
        let task = BotTask {
            id: "t-1".into(),
            title: "Ship feature".into(),
            description: "Details".into(),
            status: BotTaskStatus::Todo,
            priority: BotTaskPriority::Medium,
            assigned_agent: Some("dev".into()),
            position: 0,
            last_message_id: None,
            expected_proof: Some("cargo test".into()),
            labels: vec![],
            created_by: "operator".into(),
            created_at: "now".into(),
            updated_at: "now".into(),
            completed_at: None,
            archived_at: None,
            keep: false,
            parent_id: None,
            areas: vec![],
        };
        let normal = task_brief_for_card(&task, false);
        assert!(normal.contains("`team_tasks` action `complete`"));
        assert_eq!(normal, task_brief(&task));

        let group = task_brief_for_card(&task, true);
        assert!(group.contains("[Board task: Ship feature]\nTask ID: t-1"));
        assert!(group.contains("Expected proof: cargo test"));
        assert!(!group.contains("`team_tasks` action `complete`"));
    }
}
