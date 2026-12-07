//! Team rooms as the app shows them: a card in the chat a room was opened from, with its step,
//! members, tasks and, opened, its discussion (docs/features/team.md#team-rooms).

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoom {
    pub id: String,
    pub title: String,
    pub lead: String,
    #[serde(default)]
    pub requester: String,
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub done_criteria: String,
    pub phase: String,
    #[serde(default)]
    pub round: i64,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub members: Vec<TeamRoomMember>,
    #[serde(default)]
    pub tasks: Vec<TeamRoomTask>,
    #[serde(default)]
    pub posts: Vec<TeamRoomPost>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoomMember {
    pub bot_id: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoomTask {
    pub id: String,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub assigned_agent: Option<String>,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub reviewer: Option<String>,
    #[serde(default)]
    pub review_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoomPost {
    pub id: String,
    pub seq: i64,
    pub author: String,
    pub kind: String,
    #[serde(default)]
    pub round: i64,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TeamRoomListResponse {
    #[serde(default)]
    pub items: Vec<TeamRoom>,
}

/// The app's own notes in a room are written by this author.
pub const ROOM_AUTHOR: &str = "system:room";

impl TeamRoom {
    /// What the room is doing now, in a few words.
    pub fn status_label(&self) -> String {
        match self.phase.as_str() {
            "analyze" => {
                let members = self.members.iter().filter(|m| m.role != "lead").count();
                let posted = self.posts.iter().filter(|p| p.kind == "analysis").count();
                format!("Analyzing · {posted} of {members} posted")
            }
            "debate" => format!("Debating · round {}", self.round.max(1)),
            "decide" => "Lead is deciding".to_owned(),
            "work" => {
                let done = self.tasks.iter().filter(|t| t.is_finished()).count();
                format!("Working · {done} of {} tasks done", self.tasks.len())
            }
            "deliver" => "Lead is writing the answer".to_owned(),
            _ => match self.outcome.as_str() {
                "delivered" => "Done".to_owned(),
                "failed" => "Stopped".to_owned(),
                _ => "Closed".to_owned(),
            },
        }
    }

    pub fn is_open(&self) -> bool {
        self.phase != "closed"
    }

    /// Changes whenever anything the card shows changes.
    pub fn version_key(&self) -> String {
        format!("{}:{}:{}", self.updated_at, self.posts.len(), self.phase)
    }

    /// The lead first, then the members in the order they joined.
    pub fn member_ids(&self) -> Vec<String> {
        let mut ids = vec![self.lead.clone()];
        for member in &self.members {
            if !ids.contains(&member.bot_id) {
                ids.push(member.bot_id.clone());
            }
        }
        ids
    }
}

impl TeamRoomTask {
    /// Done, and passed its review when it has a reviewer.
    pub fn is_finished(&self) -> bool {
        self.status == "done" && (self.reviewer.is_none() || self.review_state == "passed")
    }

    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "backlog" => "Waiting",
            "in_progress" => "In progress",
            "review" => "In review",
            "blocked" => "Blocked",
            "done" => "Done",
            _ => "Unknown",
        }
    }
}

impl TeamRoomPost {
    pub fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "brief" => "Brief",
            "analysis" => "Analysis",
            "critique" => "Critique",
            "decision" => "Decision",
            "update" => "Update",
            "question" => "Question",
            "result" => "Result",
            "review" => "Review",
            "answer" => "Answer",
            _ => "Note",
        }
    }
}

#[cfg(test)]
#[path = "rooms_tests.rs"]
mod tests;
