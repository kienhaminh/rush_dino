//! Board tasks, attention items and bot Telegram status for the chat inspector's Work and
//! Communication sections (`/api/tasks`, `/api/attention`, `/api/agents/:id/telegram`), and the
//! Board page's rules: columns, sidebar views, filter, names, card meta and the drawer's links.

use serde::{Deserialize, Serialize};

use super::AgentSummary;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    pub id: String,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub assigned_agent: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub expected_proof: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotTaskListResponse {
    pub items: Vec<BotTask>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionResponse {
    #[serde(default)]
    pub items: Vec<AttentionItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTelegramStatus {
    pub state: String,
    #[serde(default)]
    pub bot_username: Option<String>,
}

/// Leading mark of a Work row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkMark {
    /// In progress.
    Running,
    /// Blocked or waiting for review.
    Waiting,
    /// Still to do.
    Todo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkItem {
    pub id: String,
    pub title: String,
    pub mark: WorkMark,
    pub status: String,
    pub assigned_agent: Option<String>,
}

/// A bot's Work: the to-do items on its plate, not what it has done. Only open tasks
/// (in progress, blocked, review, to do); a peer bot lists those assigned to it and to the bots
/// below it (`below`, from the reporting lines), Dino lists the whole team's. Ordered by how live the task is, then priority, then board order.
pub fn work_items(
    tasks: &[BotTask],
    agent_id: &str,
    below: &std::collections::HashSet<String>,
) -> Vec<WorkItem> {
    let is_main = agent_id == "main";
    let mut open: Vec<&BotTask> = tasks
        .iter()
        .filter(|t| t.status != "done")
        .filter(|t| {
            is_main
                || t
                    .assigned_agent
                    .as_deref()
                    .is_some_and(|bot| bot == agent_id || below.contains(bot))
        })
        .collect();
    open.sort_by_key(|t| (status_rank(&t.status), priority_rank(&t.priority), t.position));
    open.into_iter()
        .map(|t| WorkItem {
            id: t.id.clone(),
            title: t.title.clone(),
            mark: match t.status.as_str() {
                "in_progress" => WorkMark::Running,
                "blocked" | "review" => WorkMark::Waiting,
                _ => WorkMark::Todo,
            },
            status: t.status.clone(),
            assigned_agent: t.assigned_agent.clone(),
        })
        .collect()
}

fn completed_at(task: &BotTask) -> &str {
    task.completed_at.as_deref().unwrap_or(&task.updated_at)
}

fn status_rank(status: &str) -> u8 {
    match status {
        "in_progress" => 0,
        "blocked" => 1,
        "review" => 2,
        _ => 3,
    }
}

fn priority_rank(priority: &str) -> u8 {
    match priority {
        "urgent" => 0,
        "high" => 1,
        "medium" => 2,
        _ => 3,
    }
}

/// Board column label for a task status.
pub fn task_status_label(status: &str) -> &'static str {
    match status {
        "backlog" => "To do",
        "in_progress" => "In progress",
        "review" => "Review",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Unknown",
    }
}

/// Telegram row status line (web `BotCommunication`).
pub fn telegram_summary(status: Option<&BotTelegramStatus>, bot_name: &str) -> String {
    let username = status
        .and_then(|s| s.bot_username.as_deref())
        .filter(|u| !u.is_empty());
    match (status.map(|s| s.state.as_str()), username) {
        (Some("connected"), Some(user)) => format!("Connected · @{user}"),
        (Some("pairing"), Some(user)) => format!("Waiting to pair · @{user}"),
        _ => format!("Chat with {bot_name} outside the app"),
    }
}

// ---------------------------------------------------------------------------------------------
// Board page: read-only columns, sidebar views, the search filter, card meta and the drawer.
// ---------------------------------------------------------------------------------------------

/// One Board column: the status it holds, its label, and the hint shown while it is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardColumn {
    pub status: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

/// The five Board columns, left to right.
pub const BOARD_COLUMNS: [BoardColumn; 5] = [
    BoardColumn {
        status: "backlog",
        label: "To do",
        hint: "Queued for a bot",
    },
    BoardColumn {
        status: "in_progress",
        label: "In progress",
        hint: "Active bot work",
    },
    BoardColumn {
        status: "review",
        label: "Review",
        hint: "Awaiting verification",
    },
    BoardColumn {
        status: "blocked",
        label: "Blocked",
        hint: "Needs operator input",
    },
    BoardColumn {
        status: "done",
        label: "Done",
        hint: "Completed",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardPriority {
    Urgent,
    High,
    Medium,
    Low,
}

impl BoardPriority {
    /// Reads a task's priority; anything unknown reads as the server default, medium.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "urgent" => Self::Urgent,
            "high" => Self::High,
            "low" => Self::Low,
            _ => Self::Medium,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Urgent => "Urgent",
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
        }
    }

    /// Lit signal bars (of three): one per step above low; urgent fills all three like high.
    pub fn bar_level(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High | Self::Urgent => 3,
        }
    }
}

/// A status dot's tone. Work not yet started or awaiting a check is a hollow ring; blocked
/// stays idle, since failed tasks sync to it too, so it is not "needs you".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardDotTone {
    Queued,
    Idle,
    Running,
    Done,
}

pub fn board_status_tone(status: &str) -> BoardDotTone {
    match status {
        "backlog" | "review" => BoardDotTone::Queued,
        "in_progress" => BoardDotTone::Running,
        "done" => BoardDotTone::Done,
        _ => BoardDotTone::Idle,
    }
}

/// System linkage prefixes (`build:<session_id>`, …) that are never shown as labels.
const INTERNAL_LABEL_PREFIXES: [&str; 9] = [
    "build", "research", "office", "design", "mission", "session", "space", "run", "loop",
];

/// Spaces that file a task under them with a `<space>:<id>` label, by Space id.
const BOARD_SPACE_IDS: [&str; 4] = ["build", "research", "office", "design"];

fn label_prefix(label: &str) -> Option<&str> {
    label.trim().split_once(':').map(|(prefix, _)| prefix)
}

fn is_internal_label(label: &str) -> bool {
    label_prefix(label).is_some_and(|prefix| {
        INTERNAL_LABEL_PREFIXES
            .iter()
            .any(|p| p.eq_ignore_ascii_case(prefix))
    })
}

/// A task's labels without the internal linkage ones (searched, not shown).
fn board_visible_labels(labels: &[String]) -> Vec<&str> {
    labels
        .iter()
        .map(String::as_str)
        .filter(|label| !is_internal_label(label))
        .collect()
}

/// The Space a task belongs to: the first Space its labels name, as the Space id.
pub fn board_task_space(task: &BotTask) -> Option<&'static str> {
    task.labels.iter().find_map(|label| {
        let prefix = label_prefix(label)?;
        BOARD_SPACE_IDS
            .into_iter()
            .find(|id| id.eq_ignore_ascii_case(prefix))
    })
}

/// Display name for an assignee or author: Dino, You (the operator), a bot's name, else the id.
pub fn board_agent_name(id: &str, agents: &[AgentSummary]) -> String {
    match id {
        "main" => "Dino".to_owned(),
        "operator" => "You".to_owned(),
        _ => agents
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| id.to_owned()),
    }
}

/// A task's assignee; an empty one counts as unassigned.
pub fn board_assignee(task: &BotTask) -> Option<&str> {
    task.assigned_agent.as_deref().filter(|id| !id.is_empty())
}

/// The sidebar view the Board shows: every task, the checked bots', or one Space's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum BoardScope {
    #[default]
    All,
    /// Tasks assigned to any of these bot ids: never empty, sorted, no repeats.
    Bots(Vec<String>),
    /// Tasks filed under this Space id.
    Space(String),
}

impl BoardScope {
    /// The view for one bot.
    pub fn bot(id: impl Into<String>) -> Self {
        BoardScope::Bots(vec![id.into()])
    }

    /// Whether this bot's row is checked.
    pub fn has_bot(&self, id: &str) -> bool {
        matches!(self, BoardScope::Bots(ids) if ids.iter().any(|b| b == id))
    }

    /// Clicking a bot row checks or unchecks that bot, keeping the other checked bots. From
    /// All or a Space it starts a new bot view; unchecking the last bot goes back to All.
    pub fn toggle_bot(&self, id: &str) -> Self {
        let mut ids = match self {
            BoardScope::Bots(ids) => ids.clone(),
            _ => Vec::new(),
        };
        if let Some(at) = ids.iter().position(|b| b == id) {
            ids.remove(at);
        } else {
            ids.push(id.to_owned());
            ids.sort();
        }
        if ids.is_empty() {
            BoardScope::All
        } else {
            BoardScope::Bots(ids)
        }
    }
}

/// What the Board shows: the chosen sidebar view, narrowed by the search text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardFilter {
    pub search: String,
    pub scope: BoardScope,
}

impl BoardFilter {
    pub fn is_active(&self) -> bool {
        !self.search.trim().is_empty() || self.scope != BoardScope::All
    }

    /// The task is in the chosen view, and the search is a case-insensitive substring of its
    /// title, description or a visible label.
    pub fn matches(&self, task: &BotTask) -> bool {
        let in_view = match &self.scope {
            BoardScope::All => true,
            BoardScope::Bots(ids) => board_assignee(task).is_some_and(|a| ids.iter().any(|b| b == a)),
            BoardScope::Space(id) => board_task_space(task) == Some(id.as_str()),
        };
        if !in_view {
            return false;
        }
        let term = self.search.trim().to_lowercase();
        if term.is_empty() {
            return true;
        }
        task.title.to_lowercase().contains(&term)
            || task.description.to_lowercase().contains(&term)
            || board_visible_labels(&task.labels)
                .iter()
                .any(|label| label.to_lowercase().contains(&term))
    }
}

/// Filtered tasks per [`BOARD_COLUMNS`] entry, each column in board (`position`) order. Tasks
/// with an unknown status are left out.
pub fn board_columns<'a>(tasks: &'a [BotTask], filter: &BoardFilter) -> [Vec<&'a BotTask>; 5] {
    let mut columns: [Vec<&BotTask>; 5] = Default::default();
    for task in tasks.iter().filter(|t| filter.matches(t)) {
        if let Some(index) = BOARD_COLUMNS.iter().position(|c| c.status == task.status) {
            columns[index].push(task);
        }
    }
    for column in &mut columns {
        column.sort_by_key(|t| t.position);
    }
    columns
}

/// The Board sidebar's views with their task counts (tasks on a column only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardSidebar {
    pub all: usize,
    /// Bot ids: Dino, the peer bots by name, then any other assignee.
    pub bots: Vec<(String, usize)>,
    /// Space ids that have tasks, by id.
    pub spaces: Vec<(String, usize)>,
}

/// The sidebar's views. The chosen view keeps its row even when it no longer has tasks.
pub fn board_sidebar(
    tasks: &[BotTask],
    agents: &[AgentSummary],
    selected: &BoardScope,
) -> BoardSidebar {
    let on_board: Vec<&BotTask> = tasks
        .iter()
        .filter(|t| BOARD_COLUMNS.iter().any(|c| c.status == t.status))
        .collect();
    let count = |scope: &BoardScope| {
        let filter = BoardFilter {
            search: String::new(),
            scope: scope.clone(),
        };
        on_board.iter().filter(|t| filter.matches(t)).count()
    };

    let mut peers: Vec<&AgentSummary> = agents.iter().filter(|a| a.id != "main").collect();
    peers.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut bot_ids: Vec<String> = std::iter::once("main".to_owned())
        .chain(peers.into_iter().map(|a| a.id.clone()))
        .collect();
    let mut others: Vec<String> = on_board
        .iter()
        .filter_map(|t| board_assignee(t))
        .filter(|id| !bot_ids.iter().any(|b| b == id))
        .map(str::to_owned)
        .collect();
    if let BoardScope::Bots(ids) = selected {
        others.extend(ids.iter().filter(|id| !bot_ids.contains(id)).cloned());
    }
    others.sort();
    others.dedup();
    bot_ids.extend(others);

    let mut space_ids: Vec<String> = on_board
        .iter()
        .filter_map(|t| board_task_space(t))
        .map(str::to_owned)
        .collect();
    if let BoardScope::Space(id) = selected {
        space_ids.push(id.clone());
    }
    space_ids.sort();
    space_ids.dedup();

    BoardSidebar {
        all: on_board.len(),
        bots: bot_ids
            .into_iter()
            .map(|id| {
                let n = count(&BoardScope::bot(id.clone()));
                (id, n)
            })
            .collect(),
        spaces: space_ids
            .into_iter()
            .map(|id| {
                let n = count(&BoardScope::Space(id.clone()));
                (id, n)
            })
            .collect(),
    }
}

/// What an empty column says: its hint, or that the filter matched nothing in it.
pub fn board_empty_column_text(column: &BoardColumn, filter: &BoardFilter) -> &'static str {
    if filter.is_active() {
        "No matching tasks"
    } else {
        column.hint
    }
}

/// How the drawer shows a task's expected proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardProof {
    None,
    /// A link to a pull (or merge) request, with its number.
    PullRequest { url: String, number: u64 },
    Link(String),
    Text(String),
}

/// A bare `http(s)://…` URL with no whitespace is a link (a pull request when its path names
/// one); other text is shown as is.
pub fn board_expected_proof(value: Option<&str>) -> BoardProof {
    let Some(text) = value.map(str::trim).filter(|t| !t.is_empty()) else {
        return BoardProof::None;
    };
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    match rest {
        Some(rest) if !rest.is_empty() && !rest.chars().any(char::is_whitespace) => {
            match pull_request_number(rest) {
                Some(number) => BoardProof::PullRequest {
                    url: text.to_owned(),
                    number,
                },
                None => BoardProof::Link(text.to_owned()),
            }
        }
        _ => BoardProof::Text(text.to_owned()),
    }
}

/// Path words that name a pull or merge request (GitHub, Bitbucket, GitLab).
const PULL_REQUEST_SEGMENTS: [&str; 4] = ["pull", "pulls", "pull-requests", "merge_requests"];

/// The only hosts whose links show as "PR #n". A bot can write any proof URL, so any other
/// host stays a plain link with its full address.
const PULL_REQUEST_HOSTS: [&str; 3] = ["github.com", "gitlab.com", "bitbucket.org"];

/// The number after a pull request word in a URL's path (`host/…/pull/482/…`).
fn pull_request_number(host_and_path: &str) -> Option<u64> {
    let path = host_and_path.split(['?', '#']).next()?;
    let mut parts = path.split('/');
    let host = parts.next()?.to_ascii_lowercase();
    if !PULL_REQUEST_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let segments: Vec<&str> = parts.collect();
    segments.windows(2).find_map(|pair| {
        PULL_REQUEST_SEGMENTS
            .contains(&pair[0])
            .then(|| pair[1].parse().ok())
            .flatten()
    })
}

/// The end of a card's footer: a done task's completion time in `now`'s zone (the time
/// today, the weekday within the past week, else the date); otherwise its pull request number.
pub fn board_card_meta<Tz: chrono::TimeZone>(
    task: &BotTask,
    now: &chrono::DateTime<Tz>,
) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    if task.status != "done" {
        return match board_expected_proof(task.expected_proof.as_deref()) {
            BoardProof::PullRequest { number, .. } => Some(format!("#{number}")),
            _ => None,
        };
    }
    let at = chrono::DateTime::parse_from_rfc3339(completed_at(task).trim())
        .ok()?
        .with_timezone(&now.timezone());
    let days = (now.date_naive() - at.date_naive()).num_days();
    let format = match days {
        0 => "%H:%M",
        1..=6 => "%a",
        _ => "%b %-d",
    };
    Some(at.format(format).to_string())
}

/// What the Board body shows: loading until the first load, then an error over the columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardLoad {
    Loading,
    Error(String),
    Ready,
}

pub fn board_load_state(loaded: bool, error: Option<&str>) -> BoardLoad {
    match (loaded, error) {
        (false, _) => BoardLoad::Loading,
        (true, Some(err)) => BoardLoad::Error(err.to_owned()),
        (true, None) => BoardLoad::Ready,
    }
}

/// The drawer's task, read from the live list so it follows updates and closes when it is gone.
pub fn board_open_task<'a>(tasks: &'a [BotTask], id: Option<&str>) -> Option<&'a BotTask> {
    let id = id?;
    tasks.iter().find(|t| t.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, status: &str, agent: Option<&str>, completed: Option<&str>) -> BotTask {
        BotTask {
            id: id.to_owned(),
            title: format!("Task {id}"),
            status: status.to_owned(),
            assigned_agent: agent.map(str::to_owned),
            updated_at: "2026-11-01T00:00:00Z".to_owned(),
            completed_at: completed.map(str::to_owned),
            ..Default::default()
        }
    }

    #[test]
    fn work_is_the_bots_open_to_do_list_most_live_first() {
        let tasks = vec![
            task("old", "done", Some("main"), Some("2026-11-02T00:00:00Z")),
            task("todo", "backlog", Some("main"), None),
            task("run", "in_progress", Some("main"), None),
            task("check", "review", Some("main"), None),
            task("stuck", "blocked", None, None),
            task("theirs", "in_progress", Some("builder"), None),
        ];
        let items = work_items(&tasks, "main", &Default::default());
        let ids: Vec<_> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["run", "theirs", "stuck", "check", "todo"], "the team's open work, none done");
        let marks: Vec<_> = items.iter().map(|i| i.mark).collect();
        assert_eq!(
            marks,
            [WorkMark::Running, WorkMark::Running, WorkMark::Waiting, WorkMark::Waiting, WorkMark::Todo]
        );
    }

    #[test]
    fn peer_bot_lists_only_its_own_open_tasks_and_urgent_comes_first() {
        let mut low = task("low", "backlog", Some("builder"), None);
        low.priority = "low".to_owned();
        let mut urgent = task("urgent", "backlog", Some("builder"), None);
        urgent.priority = "urgent".to_owned();
        let tasks = vec![
            low,
            urgent,
            task("theirs", "in_progress", Some("reviewer"), None),
            task("nobody", "in_progress", None, None),
            task("finished", "done", Some("builder"), Some("2026-11-03T00:00:00Z")),
        ];
        let ids: Vec<_> = work_items(&tasks, "builder", &Default::default()).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["urgent", "low"]);
    }

    #[test]
    fn manager_lists_its_reports_tasks_too() {
        let tasks = vec![
            task("mine", "in_progress", Some("pm"), None),
            task("dev's", "in_progress", Some("dev"), None),
            task("writer's", "in_progress", Some("writer"), None),
        ];
        let below = std::collections::HashSet::from(["dev".to_owned()]);
        let items = work_items(&tasks, "pm", &below);
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["mine", "dev's"]);
    }

    #[test]
    fn telegram_summary_follows_connection_state() {
        let status = |state: &str, user: Option<&str>| BotTelegramStatus {
            state: state.to_owned(),
            bot_username: user.map(str::to_owned),
        };
        assert_eq!(
            telegram_summary(Some(&status("connected", Some("dino_bot"))), "Dino"),
            "Connected · @dino_bot"
        );
        assert_eq!(
            telegram_summary(Some(&status("pairing", Some("dino_bot"))), "Dino"),
            "Waiting to pair · @dino_bot"
        );
        assert_eq!(
            telegram_summary(None, "Dino"),
            "Chat with Dino outside the app"
        );
    }

    fn board_task(id: &str, status: &str, position: i64) -> BotTask {
        BotTask {
            id: id.to_owned(),
            title: format!("Task {id}"),
            status: status.to_owned(),
            priority: "medium".to_owned(),
            position,
            ..Default::default()
        }
    }

    fn agent(id: &str, name: &str) -> AgentSummary {
        serde_json::from_value(serde_json::json!({ "id": id, "name": name })).unwrap()
    }

    #[test]
    fn roster_lists_reports_under_their_manager() {
        let mut agents = vec![
            agent("main", "Dino"),
            agent("pm", "Pam"),
            agent("dev", "Ada"),
            agent("qa", "Quinn"),
            agent("writer", "Bea"),
            agent("intern", "Ike"),
        ];
        agents[2].reports_to = Some("pm".to_owned());
        agents[3].reports_to = Some("pm".to_owned());
        agents[5].reports_to = Some("dev".to_owned());
        let peers: Vec<&AgentSummary> = agents.iter().filter(|a| a.id != "main").collect();
        let order: Vec<(&str, usize)> = crate::models::team_order(&agents, &peers)
            .into_iter()
            .map(|(a, d)| (a.id.as_str(), d))
            .collect();
        assert_eq!(
            order,
            vec![("writer", 1), ("pm", 1), ("dev", 2), ("intern", 3), ("qa", 2)]
        );
        let below = crate::models::bots_below(&agents, "pm");
        assert_eq!(below.len(), 3);
        assert!(below.contains("intern") && !below.contains("pm"));
        assert_eq!(crate::models::bots_below(&agents, "main").len(), 5);
    }

    #[test]
    fn bot_task_reads_the_full_server_row() {
        let task: BotTask = serde_json::from_value(serde_json::json!({
            "id": "t1",
            "title": "Ship it",
            "description": "Cut the release",
            "status": "review",
            "priority": "urgent",
            "assignedAgent": "builder",
            "position": 3,
            "expectedProof": "https://example.com/pr/1",
            "labels": ["release"],
            "createdBy": "main",
            "createdAt": "2026-11-03T14:05:00Z",
            "updatedAt": "2026-11-03T15:00:00Z"
        }))
        .unwrap();
        assert_eq!(task.priority, "urgent");
        assert_eq!(task.position, 3);
        assert_eq!(task.labels, ["release"]);
        assert_eq!(task.created_by, "main");
        assert_eq!(
            task.expected_proof.as_deref(),
            Some("https://example.com/pr/1")
        );
        assert_eq!(task.completed_at, None);
    }

    #[test]
    fn internal_linkage_labels_are_hidden() {
        let labels: Vec<String> = [
            "build:3e8379",
            " Session:abc",
            "release",
            "spaces:x",
            "Run:1",
            "ui",
        ]
        .iter()
        .map(|l| (*l).to_owned())
        .collect();
        assert_eq!(board_visible_labels(&labels), ["release", "spaces:x", "ui"]);
    }

    #[test]
    fn display_names_cover_dino_you_peers_and_unknown_ids() {
        let agents = vec![agent("builder", "Builder")];
        assert_eq!(board_agent_name("main", &agents), "Dino");
        assert_eq!(board_agent_name("operator", &agents), "You");
        assert_eq!(board_agent_name("builder", &agents), "Builder");
        assert_eq!(board_agent_name("ghost", &agents), "ghost");
    }

    fn labelled(id: &str, status: &str, agent: Option<&str>, labels: &[&str]) -> BotTask {
        BotTask {
            assigned_agent: agent.map(str::to_owned),
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            ..board_task(id, status, 0)
        }
    }

    #[test]
    fn a_task_belongs_to_the_first_space_its_labels_name() {
        let space = |labels: &[&str]| board_task_space(&labelled("t", "backlog", None, labels));
        assert_eq!(space(&["ui", " Build:3e8379", "office:p1"]), Some("build"));
        assert_eq!(space(&["research:x"]), Some("research"));
        // A thread label and other linkage labels are not a Space.
        assert_eq!(space(&["build-thread:ime", "session:1", "build"]), None);
        assert_eq!(space(&[]), None);
    }

    #[test]
    fn filter_matches_the_chosen_view_and_the_search() {
        let mut task = labelled("a", "backlog", Some("builder"), &["Desktop", "build:123"]);
        task.title = "Fix SSE reconnect".to_owned();
        task.description = "Cursor resets".to_owned();

        let mut filter = BoardFilter::default();
        assert!(!filter.is_active());
        assert!(filter.matches(&task));

        filter.scope = BoardScope::bot("builder");
        assert!(filter.is_active());
        assert!(filter.matches(&task));
        filter.scope = BoardScope::bot("reviewer");
        assert!(!filter.matches(&task));
        filter.scope = BoardScope::bot("reviewer").toggle_bot("builder");
        assert!(filter.matches(&task), "any checked bot's task shows");
        // An empty assignee is nobody's.
        task.assigned_agent = Some(String::new());
        filter.scope = BoardScope::bot(String::new());
        assert!(!filter.matches(&task));

        filter.scope = BoardScope::Space("build".to_owned());
        assert!(filter.matches(&task));
        filter.scope = BoardScope::Space("office".to_owned());
        assert!(!filter.matches(&task));

        filter.scope = BoardScope::Space("build".to_owned());
        for (term, hit) in [
            ("sse", true),
            ("CURSOR", true),
            ("desk", true),
            ("123", false),
            ("  ", true),
        ] {
            filter.search = term.to_owned();
            assert_eq!(filter.matches(&task), hit, "search {term:?}");
        }

        filter.scope = BoardScope::All;
        filter.search = "  ".to_owned();
        assert!(!filter.is_active(), "a blank search is no filter");
    }

    #[test]
    fn sidebar_counts_every_bot_and_only_spaces_with_tasks() {
        let agents = vec![
            agent("reviewer", "Reviewer"),
            agent("main", "Dino"),
            agent("builder", "builder two"),
            agent("architect", "Architect"),
        ];
        let tasks = vec![
            labelled("1", "backlog", Some("builder"), &["build:s1"]),
            labelled("2", "done", Some("builder"), &["build:s2", "office:p"]),
            labelled("3", "review", Some("main"), &["research:e1"]),
            labelled("4", "blocked", Some("ghost"), &[]),
            labelled("5", "in_progress", None, &[]),
            // Not on a column: counted nowhere.
            labelled("6", "archived", Some("builder"), &["design:d"]),
        ];
        let sidebar = board_sidebar(&tasks, &agents, &BoardScope::All);
        assert_eq!(sidebar.all, 5);
        let rows = |rows: &[(String, usize)]| {
            rows.iter()
                .map(|(id, n)| format!("{id} {n}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&sidebar.bots),
            ["main 1", "architect 0", "builder 2", "reviewer 0", "ghost 1"]
        );
        assert_eq!(rows(&sidebar.spaces), ["build 2", "research 1"]);
    }

    #[test]
    fn bot_rows_check_and_uncheck_several_bots() {
        let scope = BoardScope::All.toggle_bot("reviewer").toggle_bot("builder");
        assert_eq!(
            scope,
            BoardScope::Bots(vec!["builder".to_owned(), "reviewer".to_owned()])
        );
        assert!(scope.has_bot("builder") && scope.has_bot("reviewer"));
        let scope = scope.toggle_bot("builder");
        assert_eq!(scope, BoardScope::bot("reviewer"));
        assert_eq!(scope.toggle_bot("reviewer"), BoardScope::All, "none checked is All");
        // A Space view gives way to the clicked bot.
        assert_eq!(
            BoardScope::Space("build".to_owned()).toggle_bot("builder"),
            BoardScope::bot("builder")
        );
    }

    // Failure case: the chosen view's row vanishes once its last task moves away, leaving an
    // empty board with nothing chosen in the sidebar.
    #[test]
    fn the_chosen_view_keeps_its_row_without_tasks() {
        let tasks = vec![labelled("1", "backlog", None, &["build:s1"])];
        let sidebar = board_sidebar(&tasks, &[], &BoardScope::Space("office".to_owned()));
        assert!(sidebar.spaces.contains(&("office".to_owned(), 0)));
        let sidebar = board_sidebar(&tasks, &[], &BoardScope::bot("gone"));
        assert!(sidebar.bots.contains(&("gone".to_owned(), 0)));
    }

    #[test]
    fn columns_group_by_status_in_position_order_without_reordering_input() {
        let tasks = vec![
            board_task("b2", "backlog", 2),
            board_task("r", "review", 0),
            board_task("b0", "backlog", 0),
            board_task("odd", "archived", 0),
            board_task("d", "done", 5),
            board_task("b1", "backlog", 1),
        ];
        let columns = board_columns(&tasks, &BoardFilter::default());
        let ids = |i: usize| columns[i].iter().map(|t| t.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids(0), ["b0", "b1", "b2"]);
        assert!(ids(1).is_empty());
        assert_eq!(ids(2), ["r"]);
        assert!(ids(3).is_empty());
        assert_eq!(ids(4), ["d"]);
        assert_eq!(tasks[0].id, "b2");

        let statuses: Vec<_> = BOARD_COLUMNS
            .iter()
            .map(|c| (c.status, c.label, c.hint))
            .collect();
        assert_eq!(
            statuses,
            [
                ("backlog", "To do", "Queued for a bot"),
                ("in_progress", "In progress", "Active bot work"),
                ("review", "Review", "Awaiting verification"),
                ("blocked", "Blocked", "Needs operator input"),
                ("done", "Done", "Completed"),
            ]
        );
        assert_eq!(task_status_label("backlog"), "To do");
    }

    #[test]
    fn dot_tone_rings_queued_work_and_marks_running_and_done() {
        assert_eq!(board_status_tone("backlog"), BoardDotTone::Queued);
        assert_eq!(board_status_tone("review"), BoardDotTone::Queued);
        assert_eq!(board_status_tone("in_progress"), BoardDotTone::Running);
        assert_eq!(board_status_tone("done"), BoardDotTone::Done);
        assert_eq!(board_status_tone("blocked"), BoardDotTone::Idle);
    }

    #[test]
    fn priorities_parse_label_and_fill_bars() {
        let all = [
            BoardPriority::Urgent,
            BoardPriority::High,
            BoardPriority::Medium,
            BoardPriority::Low,
        ];
        let labels: Vec<_> = all.iter().map(|p| p.label()).collect();
        assert_eq!(labels, ["Urgent", "High", "Medium", "Low"]);
        let bars: Vec<_> = all.iter().map(|p| p.bar_level()).collect();
        assert_eq!(bars, [3, 3, 2, 1]);
        assert_eq!(BoardPriority::parse("URGENT"), BoardPriority::Urgent);
        assert_eq!(BoardPriority::parse("low"), BoardPriority::Low);
        assert_eq!(BoardPriority::parse(""), BoardPriority::Medium);
    }

    #[test]
    fn expected_proof_is_a_link_only_for_a_bare_http_url() {
        assert_eq!(board_expected_proof(None), BoardProof::None);
        assert_eq!(board_expected_proof(Some("   ")), BoardProof::None);
        assert_eq!(
            board_expected_proof(Some(" https://example.com/report ")),
            BoardProof::Link("https://example.com/report".to_owned())
        );
        assert_eq!(
            board_expected_proof(Some("http://a")),
            BoardProof::Link("http://a".to_owned())
        );
        for text in [
            "https://",
            "see https://github.com/x/y/pull/1",
            "https://x.com and more",
            "ftp://x",
            "Tests pass",
        ] {
            assert_eq!(
                board_expected_proof(Some(text)),
                BoardProof::Text(text.to_owned()),
                "{text}"
            );
        }
    }

    #[test]
    fn a_pull_or_merge_request_link_carries_its_number() {
        let pr = |url: &str| match board_expected_proof(Some(url)) {
            BoardProof::PullRequest { url, number } => Some((url, number)),
            _ => None,
        };
        assert_eq!(
            pr("https://github.com/rushdino/rushdino/pull/482"),
            Some(("https://github.com/rushdino/rushdino/pull/482".to_owned(), 482))
        );
        assert_eq!(pr("https://github.com/o/r/pull/7/files").map(|p| p.1), Some(7));
        assert_eq!(
            pr("https://gitlab.com/o/r/-/merge_requests/31").map(|p| p.1),
            Some(31)
        );
        for not_pr in [
            "https://github.com/o/r/issues/4",
            "https://github.com/o/r/pull/new",
            "https://example.com/pull",
            "https://pull/12",
            // Another host would show as "PR #1" and hide where a click goes.
            "https://evil.example/o/r/pull/1",
            "https://github.com.evil.example/o/r/pull/1",
            "https://github.com@evil.example/o/r/pull/1",
        ] {
            assert_eq!(pr(not_pr), None, "{not_pr}");
        }
        assert_eq!(
            board_expected_proof(Some("https://evil.example/o/r/pull/1")),
            BoardProof::Link("https://evil.example/o/r/pull/1".to_owned())
        );
    }

    #[test]
    fn card_meta_shows_when_done_else_the_pull_request() {
        // 2026-11-04 is a Wednesday; the zone is UTC+7.
        let zone = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-04T10:00:00+07:00")
            .unwrap()
            .with_timezone(&zone);
        let done = |at: Option<&str>, updated: &str| BotTask {
            completed_at: at.map(str::to_owned),
            updated_at: updated.to_owned(),
            expected_proof: Some("https://github.com/o/r/pull/9".to_owned()),
            ..board_task("d", "done", 0)
        };
        let meta = |task: &BotTask| board_card_meta(task, &now);
        // Today in the local zone, though yesterday in UTC.
        assert_eq!(meta(&done(Some("2026-11-03T20:30:00Z"), "")).as_deref(), Some("03:30"));
        // Late yesterday is yesterday, though under 24 hours ago.
        assert_eq!(meta(&done(Some("2026-11-03T16:00:00Z"), "")).as_deref(), Some("Tue"));
        assert_eq!(meta(&done(Some("2026-11-02T09:00:00Z"), "")).as_deref(), Some("Mon"));
        assert_eq!(meta(&done(Some("2026-10-28T09:00:00Z"), "")).as_deref(), Some("Oct 28"));
        // No completion time: when it last changed.
        assert_eq!(meta(&done(None, "2026-11-04T01:00:00Z")).as_deref(), Some("08:00"));
        assert_eq!(meta(&done(None, "not a date")), None);

        let open = |proof: Option<&str>| BotTask {
            expected_proof: proof.map(str::to_owned),
            ..board_task("o", "review", 0)
        };
        assert_eq!(meta(&open(Some("https://github.com/o/r/pull/482"))).as_deref(), Some("#482"));
        assert_eq!(meta(&open(Some("https://example.com/report"))), None);
        assert_eq!(meta(&open(Some("Tests pass"))), None);
        assert_eq!(meta(&open(None)), None);
    }

    #[test]
    fn load_state_shows_loading_then_error_over_content() {
        assert_eq!(board_load_state(false, None), BoardLoad::Loading);
        assert_eq!(
            board_load_state(true, Some("timed out")),
            BoardLoad::Error("timed out".to_owned())
        );
        assert_eq!(board_load_state(true, None), BoardLoad::Ready);
    }

    #[test]
    fn open_task_follows_the_live_row() {
        let mut tasks = vec![board_task("a", "backlog", 0)];
        assert_eq!(
            board_open_task(&tasks, Some("a")).map(|t| t.id.as_str()),
            Some("a")
        );
        tasks[0].title = "Renamed".to_owned();
        assert_eq!(
            board_open_task(&tasks, Some("a")).map(|t| t.title.as_str()),
            Some("Renamed")
        );
        tasks.clear();
        assert_eq!(board_open_task(&tasks, Some("a")), None);
        assert_eq!(board_open_task(&tasks, None), None);
    }

    // Failure case: a filter that matches nothing leaves the columns saying what they hold,
    // as if the board were empty.
    #[test]
    fn an_empty_column_says_the_filter_matched_nothing() {
        let column = &BOARD_COLUMNS[0];
        assert_eq!(
            board_empty_column_text(column, &BoardFilter::default()),
            column.hint
        );
        let filter = BoardFilter {
            search: "zzz".to_owned(),
            ..Default::default()
        };
        assert_eq!(
            board_empty_column_text(column, &filter),
            "No matching tasks"
        );
        let filter = BoardFilter {
            scope: BoardScope::bot("builder"),
            ..Default::default()
        };
        assert_eq!(
            board_empty_column_text(column, &filter),
            "No matching tasks"
        );
    }
}
