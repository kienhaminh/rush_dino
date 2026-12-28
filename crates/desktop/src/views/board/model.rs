//! A request stays together as its subtasks move between states.
use std::collections::HashMap;

use serde::Deserialize;

use crate::{
    models::spaces::tags_as_text,
    theme::DotTone,
    views::chat::{parse_operator_message, roster::clean_message_preview},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TaskOutput {
    pub path: String,
    pub region: String,
    pub saved: String,
    pub current: Option<String>,
    pub space_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Task {
    #[serde(default)]
    pub outputs: Vec<TaskOutput>,
    pub task_id: String,
    pub parent_task_id: Option<String>,
    pub title: Option<String>,
    pub goal: String,
    pub origin: Option<Origin>,
    pub question_id: Option<String>,
    pub assignee_bot_id: String,
    pub status: Status,
    pub created_at: Option<i64>,
    pub due_at: Option<i64>,
    pub wake_at: Option<i64>,
    pub waiting_reason: Option<String>,
    pub acceptance: Option<String>,
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub reference_ids: Vec<String>,
    pub result: Option<String>,
    pub delivery_status: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Origin {
    pub channel: String,
    pub conversation_id: String,
    pub reply_bot_id: Option<String>,
    account_id: Option<String>,
    thread_id: Option<String>,
    source_message_id: Option<String>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Todo,
    InProgress,
    Waiting,
    Done,
    Cancelled,
}

pub(super) fn delivery_label(status: &str) -> &'static str {
    match status {
        "pending" => "Pending delivery",
        "sending" => "Sending",
        "sent" => "Sent",
        "blocked" => "Delivery blocked",
        _ => "Delivery unconfirmed",
    }
}

impl Task {
    pub fn state(&self) -> (&'static str, DotTone) {
        match self.status {
            Status::Todo => ("To do", DotTone::Idle),
            Status::InProgress => ("In progress", DotTone::Live),
            Status::Waiting if self.question_id.is_some() => ("Needs you", DotTone::Attention),
            Status::Waiting if self.wake_at.is_some() => ("Scheduled", DotTone::Idle),
            Status::Waiting if self.blocked => ("Blocked", DotTone::Attention),
            Status::Waiting => ("Waiting", DotTone::Stopped),
            Status::Done => ("Done", DotTone::Ok),
            Status::Cancelled => ("Cancelled", DotTone::Stopped),
        }
    }

    pub fn headline(&self) -> String {
        self.title
            .as_deref()
            .and_then(preview)
            .or_else(|| preview(&parse_operator_message(&tags_as_text(&self.goal)).text))
            .unwrap_or_else(|| "Untitled task".to_owned())
    }

    /// The assignee is already named beside the portrait. Leave other names
    /// and ordinary mentions in the brief intact.
    pub fn headline_for(&self, assignee: Option<&str>) -> String {
        let title = self.headline();
        if let Some(name) = assignee
            && let Some(subject) = title.strip_prefix(name).and_then(|s| s.strip_prefix(" — "))
            && !subject.is_empty()
        {
            return subject.to_owned();
        }
        title
    }

    fn section(&self) -> Section {
        if self.status == Status::Waiting && (self.question_id.is_some() || self.blocked)
            || matches!(self.delivery_status.as_deref(), Some("blocked" | "unknown"))
        {
            Section::NeedsYou
        } else if matches!(self.status, Status::Done | Status::Cancelled) {
            Section::History
        } else {
            Section::Active
        }
    }
}

// Keep internal upload identifiers out of navigation. A UUID may be the file stem,
// a directory, or a prefix followed by the human-readable name.
pub(super) fn file_label(token: &str) -> String {
    let name = token.rsplit(['/', '\\']).next().unwrap_or_default();
    let raw = name;
    let name = name.trim_start_matches(['@', '(', '[', '"', '\'']);
    for n in [36, 32] {
        if let Some(id) = name.get(..n)
            && uuid::Uuid::try_parse(id).is_ok()
        {
            let rest = name[n..].trim_start_matches(['-', '_']);
            if rest.starts_with('.') || !rest.starts_with(char::is_alphanumeric) {
                return "Attachment".to_owned();
            }
            return rest.to_owned();
        }
    }
    raw.to_owned()
}

pub(super) fn preview(text: &str) -> Option<String> {
    let line = text.lines().find_map(clean_message_preview)?;
    let mut title = String::new();
    for word in line.split_whitespace() {
        // Keep ordinary slashes in dates and abbreviations.
        let word = if word.contains(['/', '\\']) && !word.contains('.') && word.len() < 32 {
            word.to_owned()
        } else {
            file_label(word)
        };
        if word.is_empty() {
            continue;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(&word);
        if title.chars().nth(80).is_some() {
            title = title.chars().take(79).collect();
            title.truncate(title.trim_end().len());
            title.push('…');
            break;
        }
        // A short opening sentence often just introduces the request.
        if word.ends_with(['.', '!', '?']) && title.chars().count() >= 32 {
            break;
        }
    }
    (!title.is_empty()).then_some(title)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Section {
    NeedsYou,
    Active,
    History,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs You",
            Self::Active => "Active",
            Self::History => "History",
        }
    }
}

pub(super) struct Request<'a> {
    pub section: Section,
    pub tasks: Vec<&'a Task>,
}

#[derive(Hash, PartialEq, Eq)]
enum RequestKey<'a> {
    Message {
        channel: &'a str,
        account: Option<&'a str>,
        conversation: &'a str,
        thread: Option<&'a str>,
        source: &'a str,
    },
    Task(&'a str),
}

fn request_key(task: &Task) -> RequestKey<'_> {
    if let Some(origin) = &task.origin
        && let Some(source) = origin
            .source_message_id
            .as_deref()
            .filter(|s| !s.is_empty())
    {
        // A group message can address several bots. The reply bot is not part of its identity.
        RequestKey::Message {
            channel: &origin.channel,
            account: origin.account_id.as_deref(),
            conversation: &origin.conversation_id,
            thread: origin.thread_id.as_deref(),
            source,
        }
    } else {
        RequestKey::Task(task.parent_task_id.as_deref().unwrap_or(&task.task_id))
    }
}

/// The server returns newest first. Preserve that order between requests, keeping the
/// coordinating task above its children even when their answers arrive later.
pub(super) fn requests(tasks: &[Task]) -> Vec<Request<'_>> {
    let mut groups = Vec::<Request>::new();
    let mut sources = HashMap::new();
    for task in tasks {
        let pos = *sources.entry(request_key(task)).or_insert(groups.len());
        if pos == groups.len() {
            groups.push(Request {
                section: task.section(),
                tasks: vec![task],
            });
        } else {
            groups[pos].section = groups[pos].section.min(task.section());
            groups[pos].tasks.push(task);
        }
    }
    for group in &mut groups {
        group
            .tasks
            .sort_by_key(|task| (task.parent_task_id.is_some(), task.section()));
    }
    groups.sort_by_key(|group| group.section);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn task(id: &str, status: &str) -> Task {
        serde_json::from_value(json!({
            "taskId":id,"assigneeBotId":"luna","status":status,
            "origin":{"channel":"group","conversationId":"alpha","sourceMessageId":"message"},
            "goal":"Clip A","deliveryStatus":"sent"
        }))
        .unwrap()
    }

    #[test]
    fn completion_and_delivery_are_separate() {
        for (status, label) in [
            ("todo", "To do"),
            ("in_progress", "In progress"),
            ("waiting", "Waiting"),
            ("done", "Done"),
            ("cancelled", "Cancelled"),
        ] {
            let mut item = task("one", status);
            item.delivery_status = Some("unknown".into());
            assert_eq!(item.state().0, label);
            assert!(item.section() == Section::NeedsYou);
            assert_eq!(
                delivery_label(item.delivery_status.as_deref().unwrap()),
                "Delivery unconfirmed"
            );
        }
        assert_eq!(delivery_label("sent"), "Sent");
    }

    #[test]
    fn titles_prefer_the_bot_summary_and_keep_fallbacks_compact() {
        let mut item = task("one", "done");
        item.goal = "Review /MySpace/01a27831-314e-7811-beaa-febfc797ee36.mp4 and return a cut. Extra instructions".into();
        assert_eq!(item.headline(), "Review Attachment and return a cut.");
        item.title = Some("**Cắt đoạn mở đầu**\nCác bước thực hiện".to_owned());
        assert_eq!(item.headline(), "Cắt đoạn mở đầu");
        item.title = Some(" ".to_owned());
        item.goal = "Đ".repeat(500);
        assert_eq!(item.headline().chars().count(), 80);
        assert!(item.headline().ends_with('…'));
        assert_eq!(
            file_label("folder/01a27831-314e-7811-beaa-febfc797ee36-bản gốc.mov"),
            "bản gốc.mov"
        );
    }

    #[test]
    fn titles_keep_the_request_and_omit_only_the_repeated_assignee() {
        let mut item = task("one", "done");
        item.goal =
            "Anh vẫn thấy thiếu gì đó. Muốn nghe vài góc nhìn độc lập về video. Chi tiết khác."
                .into();
        assert_eq!(
            item.headline(),
            "Anh vẫn thấy thiếu gì đó. Muốn nghe vài góc nhìn độc lập về video."
        );
        item.title = Some("Luna — Đánh giá nội dung".into());
        assert_eq!(item.headline_for(Some("Luna")), "Đánh giá nội dung");
        assert_eq!(item.headline_for(Some("Lu")), "Luna — Đánh giá nội dung");
        assert_eq!(item.headline_for(None), "Luna — Đánh giá nội dung");
    }

    #[test]
    fn children_keep_their_parent_and_raise_a_question_above_other_work() {
        let mut child = task("cut", "waiting");
        child.parent_task_id = Some("project".to_owned());
        child.question_id = Some("which".to_owned());
        child.origin.as_mut().unwrap().reply_bot_id = Some("planner".into());
        let mut other = task("review", "in_progress");
        other.origin.as_mut().unwrap().conversation_id = "beta".into();
        let tasks = [
            other,
            child,
            task("project", "in_progress"),
            task("caption", "done"),
        ];
        let groups = requests(&tasks);
        assert_eq!(groups.len(), 2);
        assert!(groups[0].section == Section::NeedsYou);
        assert_eq!(groups[0].tasks[0].task_id, "project");
        assert_eq!(groups[0].tasks[2].state().0, "Needs you");
        assert_eq!(groups[1].tasks[0].task_id, "review");
    }

    #[test]
    fn missing_source_ids_never_combine_unrelated_work() {
        let tasks: Vec<_> = (0..1000)
            .map(|i| {
                let mut row = task(&i.to_string(), "done");
                row.origin.as_mut().unwrap().source_message_id = None;
                row
            })
            .collect();
        assert_eq!(requests(&tasks).len(), 1000);
        assert!(requests(&[]).is_empty());
    }
}
