//! GitHub for the pull requests linked to tasks: which account RushDino acts as (the one this
//! machine already has, see [`account`]), what those pull requests look like now, the actions
//! the operator takes on them from a task, and a tracker that refreshes them each minute and
//! writes what changed into each task's history. Only the signed operator API and the tracker
//! use it; bots reach GitHub through their own `github` tool, and no token goes to a bot or to
//! the desktop.

mod account;
pub(crate) mod actions;
mod client;
pub(crate) mod pulls;
mod tracker;

use std::{
    collections::BTreeMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use rushdino_agent::{task_evidence, BotTaskStore};
use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

pub(crate) use client::{signed_out, GithubApi, PullRef};
pub(crate) use tracker::{TrackedView, EVERY};

use crate::config_store::ConfigStore;

pub(crate) struct GithubService {
    accounts: Arc<account::Accounts>,
    http: RwLock<reqwest::Client>,
    base: RwLock<String>,
    tracker: tracker::Tracker,
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("RushDino")
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_default()
}

/// The operator-facing words of an error, without the kind prefix `Display` adds.
pub(crate) fn plain(error: &AppError) -> String {
    match error {
        AppError::Provider(message)
        | AppError::NotFound(message)
        | AppError::Conflict(message)
        | AppError::Validation(message)
        | AppError::Refused { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

impl GithubService {
    pub(crate) fn new(store: Arc<ConfigStore>) -> Self {
        Self {
            accounts: Arc::new(account::Accounts::new(store)),
            http: RwLock::new(http_client()),
            base: RwLock::new(client::API.to_owned()),
            tracker: tracker::Tracker::default(),
        }
    }

    /// GitHub as the account this machine has, if it has one.
    pub(crate) async fn api(&self) -> Option<GithubApi> {
        let token = self.accounts.token().await?;
        Some(GithubApi {
            http: self.http.read().unwrap_or_else(|e| e.into_inner()).clone(),
            base: self.base.read().unwrap_or_else(|e| e.into_inner()).clone(),
            token,
            accounts: Arc::clone(&self.accounts),
        })
    }

    pub(crate) async fn api_or_signed_out(&self) -> Result<GithubApi> {
        self.api().await.ok_or_else(signed_out)
    }

    /// The statuses of the pull requests linked to tasks, as of the last refresh.
    pub(crate) fn tracked(&self) -> TrackedView {
        self.tracker.read()
    }

    /// Reads every pull request linked to a task that is not archived, records a merge done on
    /// GitHub itself, and notes each change since the last reading in its task's history.
    pub(crate) async fn refresh(&self, pool: &Arc<SqlitePool>) -> Result<()> {
        let _turn = self.tracker.turn.lock().await;
        let linked = task_evidence::linked_pulls(pool, tracker::MAX_LINKS).await?;
        let pulls = tracker::unique_pulls(linked.iter().map(|link| link.url.as_str()));
        if pulls.is_empty() {
            self.tracker.update(|view| {
                view.pulls.clear();
                view.error = None;
            });
            return Ok(());
        }
        let Some(api) = self.api().await else {
            self.tracker.signed_out();
            return Ok(());
        };
        let refs: Vec<PullRef> = pulls.iter().map(|(_, pull)| pull.clone()).collect();
        let (login, found) = match pulls::statuses(&api, &refs).await {
            Ok(found) => found,
            Err(error) => {
                let reason = plain(&error);
                self.tracker.update(|view| view.error = Some(reason));
                return Err(error);
            }
        };
        let fresh: BTreeMap<String, pulls::PullStatus> = pulls
            .into_iter()
            .zip(found)
            .filter_map(|((url, _), status)| Some((url, status?)))
            .collect();
        let before = self.tracker.read().pulls;
        let tasks = BotTaskStore::new(Arc::clone(pool));
        for link in &linked {
            let (Some(now), Some(pull)) = (fresh.get(&link.url), PullRef::parse(&link.url)) else {
                continue;
            };
            let mut notes = Vec::new();
            if now.stage == pulls::Stage::Merged {
                if !link.merged {
                    if let Err(error) = task_evidence::merged(pool, &link.task_id, &link.url).await
                    {
                        tracing::warn!(task_id = %link.task_id, %error, "github: merge not recorded");
                        continue;
                    }
                    notes.push("was merged on GitHub");
                }
            } else if let Some(was) = before.get(&link.url) {
                notes = tracker::changes(was, now);
            }
            for change in notes {
                let body = format!("Pull request {} {change}.", pull.label());
                if let Err(error) = tasks.add_note(&link.task_id, "system", &body).await {
                    tracing::warn!(task_id = %link.task_id, %error, "github: change not noted");
                }
            }
        }
        let account = tracker::Account {
            login,
            source: api.token.source,
        };
        self.tracker.update(|view| {
            view.account = Some(account);
            view.error = None;
            view.refreshed_at = Some(chrono::Utc::now().to_rfc3339());
            view.pulls = fresh;
        });
        Ok(())
    }

    /// Refreshes in the background, after a change the board should show soon.
    pub(crate) fn refresh_soon(self: &Arc<Self>, pool: Arc<SqlitePool>) {
        let github = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(error) = github.refresh(&pool).await {
                tracing::debug!(%error, "github: refresh after a change failed");
            }
        });
    }

    /// Points requests at a stand-in for GitHub and chooses which accounts to read.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn use_github_for_tests(
        &self,
        base: &str,
        gh: Option<std::path::PathBuf>,
        env: bool,
    ) {
        *self.base.write().unwrap_or_else(|e| e.into_inner()) = base.to_owned();
        *self.http.write().unwrap_or_else(|e| e.into_inner()) = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .unwrap_or_default();
        self.accounts.set_sources_for_tests(gh, env);
    }
}

#[cfg(test)]
#[path = "github_tests.rs"]
mod tests;
