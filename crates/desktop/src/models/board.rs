//! Board tasks, attention items and bot Telegram status for the chat inspector's Work and
//! Communication sections (`/api/tasks`, `/api/attention`, `/api/agents/:id/telegram`), and the
//! Board page's rules: columns, filters, labels, names, times and the drawer's proof link.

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
    Running,
    Waiting,
    Done,
}

/// What a Work row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkTarget {
    /// An attention item (approval, blocker, …) waiting on the operator.
    Attention,
    /// A board task.
    Task {
        status: String,
        assigned_agent: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkItem {
    pub id: String,
    pub title: String,
    pub mark: WorkMark,
    pub target: WorkTarget,
}

/// Work rows for a bot, matching the web `workItems`: Dino first lists the attention items,
/// then every bot's active tasks; a peer bot lists only its own tasks. Backlog is left out,
/// active tasks keep board order, and done tasks follow, most recently completed first.
pub fn work_items(tasks: &[BotTask], attention: &[AttentionItem], agent_id: &str) -> Vec<WorkItem> {
    let is_main = agent_id == "main";
    let mut items: Vec<WorkItem> = if is_main {
        attention
            .iter()
            .map(|a| WorkItem {
                id: a.id.clone(),
                title: a.title.clone(),
                mark: WorkMark::Waiting,
                target: WorkTarget::Attention,
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut done: Vec<&BotTask> = Vec::new();
    for task in tasks {
        if !is_main && task.assigned_agent.as_deref() != Some(agent_id) {
            continue;
        }
        match task.status.as_str() {
            "backlog" => {}
            "done" => done.push(task),
            status => items.push(task_item(
                task,
                if status == "blocked" {
                    WorkMark::Waiting
                } else {
                    WorkMark::Running
                },
            )),
        }
    }
    // RFC 3339 UTC timestamps sort lexically.
    done.sort_by(|a, b| completed_at(b).cmp(completed_at(a)));
    items.extend(done.into_iter().map(|t| task_item(t, WorkMark::Done)));
    items
}

fn completed_at(task: &BotTask) -> &str {
    task.completed_at.as_deref().unwrap_or(&task.updated_at)
}

fn task_item(task: &BotTask, mark: WorkMark) -> WorkItem {
    WorkItem {
        id: task.id.clone(),
        title: task.title.clone(),
        mark,
        target: WorkTarget::Task {
            status: task.status.clone(),
            assigned_agent: task.assigned_agent.clone(),
        },
    }
}

/// Board column label for a task status.
pub fn task_status_label(status: &str) -> &'static str {
    match status {
        "backlog" => "Backlog",
        "in_progress" => "In progress",
        "review" => "Review",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Unknown",
    }
}

/// Telegram row status line and its action label (web `BotCommunication`).
pub fn telegram_summary(
    status: Option<&BotTelegramStatus>,
    bot_name: &str,
) -> (String, &'static str) {
    let username = status
        .and_then(|s| s.bot_username.as_deref())
        .filter(|u| !u.is_empty());
    match (status.map(|s| s.state.as_str()), username) {
        (Some("connected"), Some(user)) => (format!("Connected · @{user}"), "Manage"),
        (Some("connected"), None) => (format!("Chat with {bot_name} outside the app"), "Manage"),
        (Some("pairing"), Some(user)) => (format!("Waiting to pair · @{user}"), "Pair"),
        (Some("pairing"), None) => (format!("Chat with {bot_name} outside the app"), "Pair"),
        _ => (format!("Chat with {bot_name} outside the app"), "Connect"),
    }
}

// ---------------------------------------------------------------------------------------------
// Board page (web `BoardPage`, `TaskDrawer`, `taskMeta.ts`): read-only columns, filters, drawer.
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
        label: "Backlog",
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

/// Bot filter value for tasks without an assignee.
pub const BOARD_UNASSIGNED: &str = "unassigned";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardPriority {
    Urgent,
    High,
    Medium,
    Low,
}

impl BoardPriority {
    /// Filter menu order.
    pub const ALL: [Self; 4] = [Self::Urgent, Self::High, Self::Medium, Self::Low];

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

/// A status dot's tone. Blocked stays idle: failed tasks sync to it too, so it is not "needs you".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardDotTone {
    Idle,
    Running,
    Done,
}

pub fn board_status_tone(status: &str) -> BoardDotTone {
    match status {
        "in_progress" => BoardDotTone::Running,
        "done" => BoardDotTone::Done,
        _ => BoardDotTone::Idle,
    }
}

/// System linkage prefixes (`build:<session_id>`, …) that are never shown as labels.
const INTERNAL_LABEL_PREFIXES: [&str; 9] = [
    "build", "research", "office", "design", "mission", "session", "space", "run", "loop",
];

fn is_internal_label(label: &str) -> bool {
    label.trim().split_once(':').is_some_and(|(prefix, _)| {
        INTERNAL_LABEL_PREFIXES
            .iter()
            .any(|p| p.eq_ignore_ascii_case(prefix))
    })
}

/// A task's labels without the internal linkage ones.
pub fn board_visible_labels(labels: &[String]) -> Vec<&str> {
    labels
        .iter()
        .map(String::as_str)
        .filter(|label| !is_internal_label(label))
        .collect()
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

/// The Board filter bar: search, bots (ids or [`BOARD_UNASSIGNED`]) and priorities.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardFilter {
    pub search: String,
    pub bots: Vec<String>,
    pub priorities: Vec<BoardPriority>,
}

impl BoardFilter {
    pub fn is_active(&self) -> bool {
        !self.search.trim().is_empty() || !self.bots.is_empty() || !self.priorities.is_empty()
    }

    pub fn toggle_bot(&mut self, id: &str) {
        match self.bots.iter().position(|b| b == id) {
            Some(index) => {
                self.bots.remove(index);
            }
            None => self.bots.push(id.to_owned()),
        }
    }

    pub fn toggle_priority(&mut self, priority: BoardPriority) {
        match self.priorities.iter().position(|p| *p == priority) {
            Some(index) => {
                self.priorities.remove(index);
            }
            None => self.priorities.push(priority),
        }
    }

    /// Bots and priorities must match when chosen; search is a case-insensitive substring of
    /// the title, description or a visible label.
    pub fn matches(&self, task: &BotTask) -> bool {
        if !self.bots.is_empty() {
            let bot = board_assignee(task).unwrap_or(BOARD_UNASSIGNED);
            if !self.bots.iter().any(|b| b == bot) {
                return false;
            }
        }
        if !self.priorities.is_empty()
            && !self
                .priorities
                .contains(&BoardPriority::parse(&task.priority))
        {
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

/// What an empty column says: its hint, or that the filter matched nothing in it.
pub fn board_empty_column_text(column: &BoardColumn, filter: &BoardFilter) -> &'static str {
    if filter.is_active() {
        "No matching tasks"
    } else {
        column.hint
    }
}

/// Moves a filter menu's keyboard highlight over `len` options: "down" and "up" step and
/// wrap, starting from the first or last option; any other key leaves it.
pub fn board_menu_step(current: Option<usize>, len: usize, key: &str) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match (key, current) {
        ("down", None) => Some(0),
        ("down", Some(i)) => Some((i + 1) % len),
        ("up", None) => Some(len - 1),
        ("up", Some(i)) => Some((i + len - 1) % len),
        _ => current.filter(|i| *i < len),
    }
}

/// Bot filter options: Unassigned, Dino, then the peer bots.
pub fn board_bot_options(agents: &[AgentSummary]) -> Vec<String> {
    [BOARD_UNASSIGNED.to_owned(), "main".to_owned()]
        .into_iter()
        .chain(
            agents
                .iter()
                .filter(|a| a.id != "main")
                .map(|a| a.id.clone()),
        )
        .collect()
}

/// What the bot filter's trigger shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardBotTrigger {
    All,
    Unassigned,
    One(String),
    /// "N bots" after up to three avatars (Unassigned has none).
    Many {
        count: usize,
        avatars: Vec<String>,
    },
}

pub fn board_bot_trigger(selected: &[String]) -> BoardBotTrigger {
    match selected {
        [] => BoardBotTrigger::All,
        [only] if only == BOARD_UNASSIGNED => BoardBotTrigger::Unassigned,
        [only] => BoardBotTrigger::One(only.clone()),
        _ => BoardBotTrigger::Many {
            count: selected.len(),
            avatars: selected
                .iter()
                .filter(|id| *id != BOARD_UNASSIGNED)
                .take(3)
                .cloned()
                .collect(),
        },
    }
}

pub fn board_priority_trigger(selected: &[BoardPriority]) -> String {
    match selected {
        [] => "All priorities".to_owned(),
        [only] => only.label().to_owned(),
        _ => format!("{} priorities", selected.len()),
    }
}

/// A task timestamp as "Nov 3, 14:05" in `tz`; "—" when missing, the raw text when unreadable.
pub fn format_task_time<Tz: chrono::TimeZone>(value: Option<&str>, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(raw) = value.filter(|v| !v.trim().is_empty()) else {
        return "—".to_owned();
    };
    match chrono::DateTime::parse_from_rfc3339(raw.trim()) {
        Ok(at) => at.with_timezone(tz).format("%b %-d, %H:%M").to_string(),
        Err(_) => raw.to_owned(),
    }
}

/// How the drawer shows a task's expected proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardProof {
    None,
    Link(String),
    Text(String),
}

/// A bare `http(s)://…` URL with no whitespace is a link; other text is shown as is.
pub fn board_expected_proof(value: Option<&str>) -> BoardProof {
    let Some(text) = value.map(str::trim).filter(|t| !t.is_empty()) else {
        return BoardProof::None;
    };
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    match rest {
        Some(rest) if !rest.is_empty() && !rest.chars().any(char::is_whitespace) => {
            BoardProof::Link(text.to_owned())
        }
        _ => BoardProof::Text(text.to_owned()),
    }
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
    fn dino_lists_attention_then_active_then_recent_done_without_backlog() {
        let tasks = vec![
            task("old", "done", Some("builder"), Some("2026-11-02T00:00:00Z")),
            task("q", "backlog", Some("builder"), None),
            task("run", "in_progress", Some("builder"), None),
            task(
                "new",
                "done",
                Some("reviewer"),
                Some("2026-11-03T00:00:00Z"),
            ),
            task("stuck", "blocked", None, None),
        ];
        let attention = vec![AttentionItem {
            id: "a1".to_owned(),
            title: "Approve shell".to_owned(),
        }];
        let items = work_items(&tasks, &attention, "main");
        let ids: Vec<_> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a1", "run", "stuck", "new", "old"]);
        let marks: Vec<_> = items.iter().map(|i| i.mark).collect();
        assert_eq!(
            marks,
            [
                WorkMark::Waiting,
                WorkMark::Running,
                WorkMark::Waiting,
                WorkMark::Done,
                WorkMark::Done
            ]
        );
        assert_eq!(items[0].target, WorkTarget::Attention);
    }

    #[test]
    fn peer_bot_lists_only_its_own_tasks_and_no_attention() {
        let tasks = vec![
            task("mine", "review", Some("builder"), None),
            task("theirs", "in_progress", Some("reviewer"), None),
            task("nobody", "in_progress", None, None),
        ];
        let attention = vec![AttentionItem {
            id: "a1".to_owned(),
            title: "Approve".to_owned(),
        }];
        let items = work_items(&tasks, &attention, "builder");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "mine");
    }

    #[test]
    fn telegram_summary_follows_connection_state() {
        let status = |state: &str, user: Option<&str>| BotTelegramStatus {
            state: state.to_owned(),
            bot_username: user.map(str::to_owned),
        };
        assert_eq!(
            telegram_summary(Some(&status("connected", Some("dino_bot"))), "Dino"),
            ("Connected · @dino_bot".to_owned(), "Manage")
        );
        assert_eq!(
            telegram_summary(Some(&status("pairing", Some("dino_bot"))), "Dino"),
            ("Waiting to pair · @dino_bot".to_owned(), "Pair")
        );
        assert_eq!(
            telegram_summary(None, "Dino"),
            ("Chat with Dino outside the app".to_owned(), "Connect")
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

    #[test]
    fn filter_matches_bots_priorities_and_search() {
        let mut task = board_task("a", "backlog", 0);
        task.title = "Fix SSE reconnect".to_owned();
        task.description = "Cursor resets".to_owned();
        task.labels = vec!["Desktop".to_owned(), "build:123".to_owned()];
        task.assigned_agent = Some(String::new());

        let mut filter = BoardFilter::default();
        assert!(!filter.is_active());
        assert!(filter.matches(&task));

        // An empty assignee counts as unassigned.
        filter.toggle_bot(BOARD_UNASSIGNED);
        assert!(filter.is_active());
        assert!(filter.matches(&task));
        filter.toggle_bot(BOARD_UNASSIGNED);
        filter.toggle_bot("builder");
        assert!(!filter.matches(&task));
        task.assigned_agent = Some("builder".to_owned());
        assert!(filter.matches(&task));

        filter.toggle_priority(BoardPriority::Urgent);
        assert!(!filter.matches(&task));
        filter.toggle_priority(BoardPriority::Medium);
        assert!(filter.matches(&task));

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

        filter.search = "  ".to_owned();
        filter.bots.clear();
        filter.priorities.clear();
        assert!(!filter.is_active(), "a blank search is no filter");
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
                ("backlog", "Backlog", "Queued for a bot"),
                ("in_progress", "In progress", "Active bot work"),
                ("review", "Review", "Awaiting verification"),
                ("blocked", "Blocked", "Needs operator input"),
                ("done", "Done", "Completed"),
            ]
        );
    }

    #[test]
    fn dot_tone_marks_only_running_and_done() {
        assert_eq!(board_status_tone("in_progress"), BoardDotTone::Running);
        assert_eq!(board_status_tone("done"), BoardDotTone::Done);
        for status in ["backlog", "review", "blocked"] {
            assert_eq!(board_status_tone(status), BoardDotTone::Idle, "{status}");
        }
    }

    #[test]
    fn priorities_parse_label_and_fill_bars() {
        let order: Vec<_> = BoardPriority::ALL.iter().map(|p| p.label()).collect();
        assert_eq!(order, ["Urgent", "High", "Medium", "Low"]);
        let bars: Vec<_> = BoardPriority::ALL.iter().map(|p| p.bar_level()).collect();
        assert_eq!(bars, [3, 3, 2, 1]);
        assert_eq!(BoardPriority::parse("URGENT"), BoardPriority::Urgent);
        assert_eq!(BoardPriority::parse("low"), BoardPriority::Low);
        assert_eq!(BoardPriority::parse(""), BoardPriority::Medium);
    }

    #[test]
    fn filter_options_and_trigger_labels() {
        let agents = vec![
            agent("builder", "Builder"),
            agent("main", "Dino"),
            agent("reviewer", "Reviewer"),
        ];
        assert_eq!(
            board_bot_options(&agents),
            ["unassigned", "main", "builder", "reviewer"]
        );

        let ids = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(board_bot_trigger(&[]), BoardBotTrigger::All);
        assert_eq!(
            board_bot_trigger(&ids(&["unassigned"])),
            BoardBotTrigger::Unassigned
        );
        assert_eq!(
            board_bot_trigger(&ids(&["builder"])),
            BoardBotTrigger::One("builder".to_owned())
        );
        assert_eq!(
            board_bot_trigger(&ids(&["unassigned", "a", "b", "c", "d"])),
            BoardBotTrigger::Many {
                count: 5,
                avatars: ids(&["a", "b", "c"]),
            }
        );

        assert_eq!(board_priority_trigger(&[]), "All priorities");
        assert_eq!(board_priority_trigger(&[BoardPriority::High]), "High");
        assert_eq!(
            board_priority_trigger(&[BoardPriority::High, BoardPriority::Low]),
            "2 priorities"
        );
    }

    #[test]
    fn task_times_format_in_the_given_zone() {
        let utc = chrono::Utc;
        let plus7 = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        assert_eq!(
            format_task_time(Some("2026-11-03T14:05:00Z"), &utc),
            "Nov 3, 14:05"
        );
        assert_eq!(
            format_task_time(Some("2026-11-03T20:30:00Z"), &plus7),
            "Nov 4, 03:30"
        );
        assert_eq!(format_task_time(Some("not a date"), &utc), "not a date");
        assert_eq!(format_task_time(None, &utc), "—");
        assert_eq!(format_task_time(Some(""), &utc), "—");
    }

    #[test]
    fn expected_proof_is_a_link_only_for_a_bare_http_url() {
        assert_eq!(board_expected_proof(None), BoardProof::None);
        assert_eq!(board_expected_proof(Some("   ")), BoardProof::None);
        assert_eq!(
            board_expected_proof(Some(" https://github.com/x/pull/1 ")),
            BoardProof::Link("https://github.com/x/pull/1".to_owned())
        );
        assert_eq!(
            board_expected_proof(Some("http://a")),
            BoardProof::Link("http://a".to_owned())
        );
        for text in [
            "https://",
            "see https://x.com",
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
            priorities: vec![BoardPriority::Urgent],
            ..Default::default()
        };
        assert_eq!(
            board_empty_column_text(column, &filter),
            "No matching tasks"
        );
    }

    // Failure case: the arrow keys do not move the filter menu's highlight, or run off its ends.
    #[test]
    fn the_filter_menu_highlight_steps_and_wraps() {
        assert_eq!(board_menu_step(None, 4, "down"), Some(0));
        assert_eq!(board_menu_step(None, 4, "up"), Some(3));
        assert_eq!(board_menu_step(Some(3), 4, "down"), Some(0));
        assert_eq!(board_menu_step(Some(0), 4, "up"), Some(3));
        assert_eq!(board_menu_step(Some(1), 4, "enter"), Some(1));
        assert_eq!(board_menu_step(Some(5), 4, "x"), None);
        assert_eq!(board_menu_step(None, 0, "down"), None);
    }
}
