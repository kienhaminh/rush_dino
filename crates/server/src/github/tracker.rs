//! Keeps the pull requests linked to tasks current. Each refresh reads them from GitHub, records
//! a merge done on GitHub itself, and writes each change worth knowing (failing checks, a review,
//! conflicts, closing) into the task's history as a system note. The statuses live in memory:
//! after a restart the first refresh only sets the starting point.

use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

use serde::Serialize;

use super::{
    account::TokenSource,
    client::{PullRef, SIGNED_OUT},
    pulls::{Checks, Mergeability, PullStatus, ReviewDecision, Stage},
};

/// How often the background worker refreshes.
pub(crate) const EVERY: Duration = Duration::from_secs(60);
/// Links read from the database per refresh.
pub(super) const MAX_LINKS: u32 = 200;
/// Pull requests asked of GitHub per refresh.
pub(super) const MAX_PULLS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub login: String,
    pub source: TokenSource,
}

/// What the task board shows of linked pull requests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedView {
    /// The account the statuses were read as.
    pub account: Option<Account>,
    /// Why the last refresh could not finish; the statuses are then the ones before it.
    pub error: Option<String>,
    /// No GitHub account to read them as: signing in helps.
    pub signed_out: bool,
    pub refreshed_at: Option<String>,
    /// By the link exactly as the task holds it.
    pub pulls: BTreeMap<String, PullStatus>,
}

#[derive(Default)]
pub(super) struct Tracker {
    pub(super) view: std::sync::RwLock<TrackedView>,
    /// One refresh at a time.
    pub(super) turn: tokio::sync::Mutex<()>,
}

impl Tracker {
    pub(super) fn read(&self) -> TrackedView {
        self.view.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(super) fn update(&self, change: impl FnOnce(&mut TrackedView)) {
        change(&mut self.view.write().unwrap_or_else(|e| e.into_inner()));
    }

    pub(super) fn signed_out(&self) {
        self.update(|view| {
            view.account = None;
            view.signed_out = true;
            view.error = Some(SIGNED_OUT.to_owned());
        });
    }
}

/// The links to ask GitHub about: each pull request once, in the order given, at most
/// [`MAX_PULLS`].
pub(super) fn unique_pulls<'a>(urls: impl Iterator<Item = &'a str>) -> Vec<(String, PullRef)> {
    let mut seen = HashSet::new();
    urls.filter(|url| seen.insert(url.to_owned()))
        .filter_map(|url| Some((url.to_owned(), PullRef::parse(url)?)))
        .take(MAX_PULLS)
        .collect()
}

/// What changed between two readings of an unmerged pull request, as the end of a sentence
/// that starts "Pull request owner/repo#1 …". Checks starting or passing for the first time,
/// and anything a merge settles, are left out.
pub(super) fn changes(was: &PullStatus, now: &PullStatus) -> Vec<&'static str> {
    let mut out = Vec::new();
    match (was.stage, now.stage) {
        (Stage::Open | Stage::Draft, Stage::Closed) => out.push("was closed without merging"),
        (Stage::Closed, Stage::Open | Stage::Draft) => out.push("was reopened"),
        (Stage::Draft, Stage::Open) => out.push("is ready for review"),
        (Stage::Open, Stage::Draft) => out.push("went back to draft"),
        _ => {}
    }
    if !matches!(now.stage, Stage::Open | Stage::Draft) {
        return out;
    }
    if now.checks == Some(Checks::Failing) && was.checks != Some(Checks::Failing) {
        out.push("has failing checks");
    }
    if now.checks == Some(Checks::Passing) && was.checks == Some(Checks::Failing) {
        out.push("passes its checks again");
    }
    if now.review != was.review {
        match now.review {
            Some(ReviewDecision::Approved) => out.push("was approved"),
            Some(ReviewDecision::ChangesRequested) => out.push("got a request for changes"),
            _ => {}
        }
    }
    if now.merge == Some(Mergeability::Conflicts) && was.merge != Some(Mergeability::Conflicts) {
        out.push("has merge conflicts");
    }
    out
}

#[cfg(test)]
#[path = "tracker_tests.rs"]
mod tests;
