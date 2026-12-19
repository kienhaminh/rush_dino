//! GitHub pull requests linked to Board tasks (`/api/tasks/pull-requests` and
//! `/api/tasks/:id/pull-request`): their status in a few words for cards, and the review picture
//! the task's pull request dialog shows. Values the server adds later read as unknown, never as
//! a failed load.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};

/// Reads an unknown enum value as `None` instead of failing the whole answer.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullStage {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullChecks {
    Passing,
    Failing,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullReview {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullMerge {
    Ready,
    Behind,
    Blocked,
    Conflicts,
    Checking,
}

/// How a status reads at a glance; the view picks the dot colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullLook {
    /// Ready, approved, merged.
    Good,
    /// Checks or GitHub still working.
    Running,
    /// The operator is needed: a review, an update, changes asked for.
    Attention,
    /// Failing checks or conflicts.
    Bad,
    /// Nothing to do: a draft, a closed pull request, no news.
    Quiet,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullStatus {
    pub url: String,
    pub number: u64,
    #[serde(default)]
    pub title: String,
    #[serde(deserialize_with = "lenient")]
    pub stage: Option<PullStage>,
    #[serde(default, deserialize_with = "lenient")]
    pub checks: Option<PullChecks>,
    #[serde(default, deserialize_with = "lenient")]
    pub review: Option<PullReview>,
    #[serde(default, deserialize_with = "lenient")]
    pub merge: Option<PullMerge>,
    #[serde(default)]
    pub author: Option<String>,
    /// The GitHub account RushDino uses opened it.
    #[serde(default)]
    pub yours: bool,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub head: String,
}

impl PullStatus {
    /// The one thing worth saying about it now, most pressing first.
    pub fn summary(&self) -> (&'static str, PullLook) {
        match self.stage {
            Some(PullStage::Merged) => return ("Merged", PullLook::Good),
            Some(PullStage::Closed) => return ("Closed", PullLook::Quiet),
            Some(PullStage::Draft) => return ("Draft", PullLook::Quiet),
            Some(PullStage::Open) => {}
            None => return ("Open", PullLook::Quiet),
        }
        if self.merge == Some(PullMerge::Conflicts) {
            return ("Conflicts", PullLook::Bad);
        }
        if self.checks == Some(PullChecks::Failing) {
            return ("Checks failing", PullLook::Bad);
        }
        if self.review == Some(PullReview::ChangesRequested) {
            return ("Changes requested", PullLook::Attention);
        }
        if self.merge == Some(PullMerge::Ready) {
            return ("Ready to merge", PullLook::Good);
        }
        if self.checks == Some(PullChecks::Pending) {
            return ("Checks running", PullLook::Running);
        }
        if self.merge == Some(PullMerge::Behind) {
            return ("Behind base", PullLook::Attention);
        }
        match (self.review, self.merge) {
            (Some(PullReview::ReviewRequired), _) => ("Needs review", PullLook::Attention),
            (Some(PullReview::Approved), _) => ("Approved", PullLook::Good),
            (_, Some(PullMerge::Checking)) => ("Checking", PullLook::Running),
            (_, Some(PullMerge::Blocked)) => ("Blocked", PullLook::Attention),
            _ => ("Open", PullLook::Quiet),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullAccount {
    pub login: String,
    /// environment, connector or github_cli.
    #[serde(default)]
    pub source: String,
}

/// The statuses of every pull request linked to a task, by the link as the task holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedPulls {
    #[serde(default)]
    pub account: Option<PullAccount>,
    /// Why the last refresh could not finish (signed out, GitHub refused).
    #[serde(default)]
    pub error: Option<String>,
    /// No GitHub account on the server's machine: signing in helps.
    #[serde(default)]
    pub signed_out: bool,
    #[serde(default)]
    pub pulls: BTreeMap<String, PullStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullFile {
    pub path: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullCheck {
    pub name: String,
    /// passing, failing, pending, skipped or neutral.
    pub state: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullReviewEntry {
    pub author: String,
    /// approved, changes_requested, commented, dismissed or pending.
    pub state: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullComment {
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub at: String,
}

/// One entry of the conversation: a review or a comment, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullEvent {
    pub author: String,
    /// "approved", "requested changes", "reviewed" or "commented".
    pub verb: &'static str,
    pub body: String,
    pub at: String,
}

/// What the task's pull request dialog shows. The first fields are the dialog's original
/// answer; servers before review support send only those.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullDetail {
    pub title: String,
    pub head: String,
    pub base: String,
    pub sha: String,
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub mergeable: Option<bool>,
    pub mergeable_state: String,
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub status: Option<PullStatus>,
    #[serde(default)]
    pub viewer: String,
    #[serde(default)]
    pub can_review: bool,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub changed_files: u64,
    #[serde(default)]
    pub files: Vec<PullFile>,
    #[serde(default)]
    pub check_runs: Vec<PullCheck>,
    #[serde(default)]
    pub reviews: Vec<PullReviewEntry>,
    #[serde(default)]
    pub comments: Vec<PullComment>,
}

impl PullDetail {
    /// Why merging is not offered now, if it is not. GitHub must report the pull request open,
    /// out of draft, mergeable and clean (required reviews and checks done).
    pub fn merge_blocked(&self) -> Option<&'static str> {
        if self.merged {
            Some("Already merged on GitHub.")
        } else if self.state != "open" {
            Some("This pull request is closed.")
        } else if self.draft {
            Some("Mark it ready for review before merging.")
        } else if self.mergeable == Some(false) {
            Some("Resolve the conflicts before merging.")
        } else if self.mergeable.is_none() || self.mergeable_state == "unknown" {
            Some("GitHub is still checking whether it can merge. Try again in a moment.")
        } else if self.mergeable_state == "behind" {
            Some("Update the branch with its base before merging.")
        } else if self.mergeable_state != "clean" {
            Some("Required reviews or checks are not done yet.")
        } else {
            None
        }
    }

    /// The server can review, comment and change the pull request (not only merge it).
    pub fn supports_review(&self) -> bool {
        self.status.is_some()
    }

    /// The description as written, without HTML comments (hidden markers bots and templates
    /// leave), trimmed.
    pub fn description(&self) -> String {
        let mut text = String::with_capacity(self.body.len());
        let mut rest = self.body.as_str();
        while let Some(start) = rest.find("<!--") {
            text.push_str(&rest[..start]);
            match rest[start..].find("-->") {
                Some(end) => rest = &rest[start + end + 3..],
                None => {
                    rest = "";
                    break;
                }
            }
        }
        text.push_str(rest);
        text.trim().to_owned()
    }

    /// The description's first paragraph, cut near `max_chars` at a word, and whether more of
    /// the description is left to show.
    pub fn lede(&self, max_chars: usize) -> (String, bool) {
        let description = self.description();
        let first = description
            .split("\n\n")
            .map(str::trim)
            .find(|part| !part.is_empty())
            .unwrap_or_default();
        let mut lede = first.to_owned();
        if lede.chars().count() > max_chars {
            // One character more shows whether the cut falls at a word's end.
            let cut: String = lede.chars().take(max_chars + 1).collect();
            let end = cut.rfind(char::is_whitespace).unwrap_or_else(|| {
                cut.char_indices()
                    .nth(max_chars)
                    .map_or(cut.len(), |(at, _)| at)
            });
            lede = format!("{}…", cut[..end].trim_end());
        }
        let more = lede.len() < description.len();
        (lede, more)
    }

    /// The checks in a few words: failing first, then running, else how many passed.
    pub fn checks_summary(&self) -> Option<(String, PullLook)> {
        let total = self.check_runs.len();
        let count = |state: &str| self.check_runs.iter().filter(|c| c.state == state).count();
        let (failing, pending) = (count("failing"), count("pending"));
        if total == 0 {
            None
        } else if failing > 0 {
            Some((format!("{failing} of {total} failing"), PullLook::Bad))
        } else if pending > 0 {
            Some((format!("{pending} of {total} running"), PullLook::Running))
        } else {
            Some((format!("{total} passed"), PullLook::Good))
        }
    }

    /// The conversation in a few words: "1 approval, 2 comments".
    pub fn conversation_summary(&self) -> Option<String> {
        let events = self.conversation();
        let count = |verb: &str| events.iter().filter(|e| e.verb == verb).count();
        let parts: Vec<String> = [
            (count("approved"), "approval", "approvals"),
            (
                count("requested changes"),
                "change request",
                "change requests",
            ),
            (
                count("commented") + count("reviewed"),
                "comment",
                "comments",
            ),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
        .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Reviews with something to show and comments, oldest first.
    pub fn conversation(&self) -> Vec<PullEvent> {
        let reviews = self.reviews.iter().filter_map(|review| {
            let verb = match review.state.as_str() {
                "approved" => "approved",
                "changes_requested" => "requested changes",
                "commented" => "reviewed",
                _ => return None,
            };
            if verb == "reviewed" && review.body.trim().is_empty() {
                return None;
            }
            Some(PullEvent {
                author: review.author.clone(),
                verb,
                body: review.body.trim().to_owned(),
                at: review.at.clone().unwrap_or_default(),
            })
        });
        let comments = self.comments.iter().map(|comment| PullEvent {
            author: comment.author.clone(),
            verb: "commented",
            body: comment.body.trim().to_owned(),
            at: comment.at.clone(),
        });
        let mut events: Vec<PullEvent> = reviews.chain(comments).collect();
        // RFC 3339 times from one server sort as text.
        events.sort_by(|a, b| a.at.cmp(&b.at));
        events
    }
}

/// `owner/repo` and the number of a pull request page.
pub fn pull_repo_and_number(url: &str) -> Option<(String, u64)> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty() || repo.is_empty() || parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?.parse::<u64>().ok()?;
    (number > 0 && parts.next().is_none()).then(|| (format!("{owner}/{repo}"), number))
}

#[cfg(test)]
#[path = "pull_request_tests.rs"]
mod tests;
