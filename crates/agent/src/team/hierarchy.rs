//! Who reports to whom among bots (`bots.reports_to`), and the board rights that follow from it.
//!
//! Main (Dino) is the root: a bot with no `reports_to`, or one naming a bot that no longer exists,
//! reports to Main. A bot manages every bot below it (its branch). Main and the operator manage
//! everyone. Messaging is never limited by the hierarchy; only board writes are.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use sqlx::{Row, SqlitePool};

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{agent_manager::MAIN_BOT_SLUG, team_ops::normalize_agent_name};

/// Deepest chain allowed below Main (Main → PM → lead → worker → helper).
pub const MAX_DEPTH: usize = 4;
/// Tasks a bot may pull one after another before a person or a manager touches its board.
pub const MAX_AUTOPULL_STREAK: i64 = 10;
/// The operator acting through the app; like Main it manages every board.
pub const OPERATOR: &str = "operator";

/// An operator-issued, temporary permission on one bot's board.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardGrant {
    pub id: String,
    pub delegate: String,
    pub board: String,
    pub scope: String,
    pub expires_at: String,
    pub created_at: String,
    pub revoked_at: Option<String>,
}

fn grant_time(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .expect("board grant timestamp is valid")
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn grant_from_row(row: sqlx::sqlite::SqliteRow) -> BoardGrant {
    BoardGrant {
        id: row.get("id"),
        delegate: row.get("delegate"),
        board: row.get("board"),
        scope: row.get("scope"),
        expires_at: grant_time(row.get("expires_at")),
        created_at: grant_time(row.get("created_at")),
        revoked_at: row.get::<Option<i64>, _>("revoked_at").map(grant_time),
    }
}

/// A snapshot of the reporting lines among bots.
#[derive(Debug, Clone, Default)]
pub struct Org {
    parent: HashMap<String, String>,
    main_id: String,
}

impl Org {
    /// Builds an org from `(bot, reports_to)` pairs; unknown or empty managers fall back to Main.
    pub fn from_pairs<I, S>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (S, Option<S>)>,
        S: AsRef<str>,
    {
        Self::from_pairs_with_main(pairs, MAIN_BOT_SLUG)
    }

    pub fn from_pairs_with_main<I, S>(pairs: I, main_id: &str) -> Self
    where
        I: IntoIterator<Item = (S, Option<S>)>,
        S: AsRef<str>,
    {
        let pairs: Vec<(String, Option<String>)> = pairs
            .into_iter()
            .map(|(id, to)| (id.as_ref().to_owned(), to.map(|s| s.as_ref().to_owned())))
            .collect();
        let known: HashSet<&str> = pairs.iter().map(|(id, _)| id.as_str()).collect();
        let mut parent = HashMap::new();
        for (id, to) in &pairs {
            if id == main_id {
                continue;
            }
            let manager = to
                .as_deref()
                .map(normalize_agent_name)
                .filter(|m| !m.is_empty() && m != id && known.contains(m.as_str()))
                .unwrap_or_else(|| main_id.to_owned());
            parent.insert(id.clone(), manager);
        }
        let mut org = Self {
            parent,
            main_id: main_id.to_owned(),
        };
        // A cycle written outside this module (hand-edited DB) is cut back to Main.
        let ids: Vec<String> = org.parent.keys().cloned().collect();
        for id in ids {
            if org.has_cycle_from(&id) {
                org.parent.insert(id, main_id.to_owned());
            }
        }
        org
    }

    pub fn main_id(&self) -> &str {
        &self.main_id
    }

    fn has_cycle_from(&self, id: &str) -> bool {
        let mut seen = HashSet::new();
        let mut cur = id.to_owned();
        while let Some(next) = self.parent.get(&cur) {
            if !seen.insert(cur.clone()) {
                return true;
            }
            cur = next.clone();
        }
        false
    }

    /// The bot's direct manager; `None` for Main.
    pub fn manager_of(&self, bot: &str) -> Option<&str> {
        if bot == self.main_id.as_str() {
            return None;
        }
        Some(
            self.parent
                .get(bot)
                .map(String::as_str)
                .unwrap_or(self.main_id.as_str()),
        )
    }

    /// Managers above the bot, nearest first, ending with Main.
    pub fn chain(&self, bot: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = bot.to_owned();
        while let Some(next) = self.manager_of(&cur) {
            if out.iter().any(|m| m == next) {
                break;
            }
            out.push(next.to_owned());
            cur = next.to_owned();
        }
        out
    }

    /// How many managers sit above the bot (Main is 0, a bot under Main is 1).
    pub fn depth(&self, bot: &str) -> usize {
        self.chain(bot).len()
    }

    /// Direct reports of `bot`.
    pub fn reports_of(&self, bot: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .parent
            .iter()
            .filter(|(_, m)| m.as_str() == bot)
            .map(|(id, _)| id.clone())
            .collect();
        out.sort();
        out
    }

    /// The bot and everyone below it.
    pub fn branch(&self, bot: &str) -> HashSet<String> {
        let mut out = HashSet::from([bot.to_owned()]);
        if bot == self.main_id.as_str() || bot == OPERATOR {
            out.extend(self.parent.keys().cloned());
            out.insert(self.main_id.clone());
            return out;
        }
        let mut stack = vec![bot.to_owned()];
        while let Some(cur) = stack.pop() {
            for child in self.reports_of(&cur) {
                if out.insert(child.clone()) {
                    stack.push(child);
                }
            }
        }
        out
    }

    /// True when `actor` manages `bot` (is above it). Main and the operator manage everyone.
    pub fn manages(&self, actor: &str, bot: &str) -> bool {
        if actor == bot {
            return false;
        }
        if actor == self.main_id.as_str() || actor == OPERATOR {
            return true;
        }
        self.chain(bot).iter().any(|m| m == actor)
    }

    /// The nearest bot that manages both (Main at worst).
    pub fn common_manager(&self, a: &str, b: &str) -> String {
        if self.manages(a, b) {
            return a.to_owned();
        }
        if self.manages(b, a) {
            return b.to_owned();
        }
        let chain_a = self.chain(a);
        let above_b: HashSet<String> = self.chain(b).into_iter().collect();
        for m in &chain_a {
            if above_b.contains(m) {
                return m.clone();
            }
        }
        self.main_id.clone()
    }

    /// Checks that `bot` may report to `manager`: both exist, no cycle, and depth stays in bounds.
    pub fn check_reports_to(&self, bot: &str, manager: &str) -> Result<()> {
        if bot == self.main_id.as_str() {
            return Err(refused(
                "main_has_no_manager",
                "Main is the top of the team and reports to no bot",
            ));
        }
        if bot == manager {
            return Err(refused("self_manager", "a bot cannot report to itself"));
        }
        if manager != self.main_id.as_str() && !self.parent.contains_key(manager) {
            return Err(AppError::Validation(format!("unknown agent: {manager}")));
        }
        if self.branch(bot).contains(manager) {
            return Err(refused(
                "reporting_cycle",
                &format!("`{manager}` is below `{bot}`, so `{bot}` cannot report to it"),
            ));
        }
        let below = self
            .branch(bot)
            .iter()
            .map(|id| self.depth(id).saturating_sub(self.depth(bot)))
            .max()
            .unwrap_or(0);
        if self.depth(manager) + 1 + below > MAX_DEPTH {
            return Err(refused(
                "hierarchy_too_deep",
                &format!("the team may be at most {MAX_DEPTH} levels below Main"),
            ));
        }
        Ok(())
    }
}

fn refused(code: &'static str, message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code,
        message: message.to_owned(),
    }
}

/// Reads and writes the reporting lines and auto-pull switches kept on `bots`.
#[derive(Clone)]
pub struct HierarchyStore {
    pool: Arc<SqlitePool>,
}

impl HierarchyStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn create_board_grant(
        &self,
        delegate: &str,
        board: &str,
        scope: &str,
        expires_at: &str,
    ) -> Result<BoardGrant> {
        let delegate = rushdino_common::bot_identity::resolve(self.pool.as_ref(), delegate).await?;
        let board = rushdino_common::bot_identity::resolve(self.pool.as_ref(), board).await?;
        if delegate == board {
            return Err(AppError::Validation(
                "a bot already has access to its own board".into(),
            ));
        }
        if !matches!(scope, "read" | "edit") {
            return Err(AppError::Validation("scope must be read or edit".into()));
        }
        let expiry = chrono::DateTime::parse_from_rfc3339(expires_at)
            .map_err(|_| AppError::Validation("expiresAt must be an RFC3339 timestamp".into()))?
            .timestamp_millis();
        let now = chrono::Utc::now().timestamp_millis();
        if expiry <= now {
            return Err(AppError::Validation(
                "expiresAt must be in the future".into(),
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO board_grants (id, delegate, board, scope, expires_at, created_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(&id).bind(&delegate).bind(&board).bind(scope).bind(expiry).bind(now)
            .execute(self.pool.as_ref()).await?;
        Ok(BoardGrant {
            id,
            delegate,
            board,
            scope: scope.to_owned(),
            expires_at: grant_time(expiry),
            created_at: grant_time(now),
            revoked_at: None,
        })
    }

    pub async fn list_board_grants(&self) -> Result<Vec<BoardGrant>> {
        let rows = sqlx::query("SELECT id, delegate, board, scope, expires_at, created_at, revoked_at FROM board_grants ORDER BY created_at DESC, id")
            .fetch_all(self.pool.as_ref()).await?;
        Ok(rows.into_iter().map(grant_from_row).collect())
    }

    pub async fn revoke_board_grant(&self, id: &str) -> Result<()> {
        let result = sqlx::query(
            "UPDATE board_grants SET revoked_at = COALESCE(revoked_at, ?) WHERE id = ?",
        )
        .bind(chrono::Utc::now().timestamp_millis())
        .bind(id)
        .execute(self.pool.as_ref())
        .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown board grant: {id}")));
        }
        Ok(())
    }

    pub(crate) async fn active_board_grants(&self, delegate: &str) -> Result<Vec<BoardGrant>> {
        let rows = sqlx::query("SELECT id, delegate, board, scope, expires_at, created_at, revoked_at FROM board_grants WHERE delegate = ? AND revoked_at IS NULL AND expires_at > ?")
            .bind(delegate).bind(chrono::Utc::now().timestamp_millis()).fetch_all(self.pool.as_ref()).await?;
        Ok(rows.into_iter().map(grant_from_row).collect())
    }

    /// Loads the org from `bots`.
    pub async fn org(&self) -> Result<Org> {
        let rows = sqlx::query("SELECT id, reports_to FROM bots")
            .fetch_all(self.pool.as_ref())
            .await?;
        let main_id = rushdino_common::bot_identity::main_id(self.pool.as_ref()).await?;
        Ok(Org::from_pairs_with_main(
            rows.into_iter().map(|row| {
                (
                    row.get::<String, _>("id"),
                    row.get::<Option<String>, _>("reports_to"),
                )
            }),
            &main_id,
        ))
    }

    /// Sets whom `bot` reports to; `None` or `main` puts it directly under Main.
    pub async fn set_reports_to(&self, bot: &str, manager: Option<&str>) -> Result<()> {
        let bot = rushdino_common::bot_identity::resolve(self.pool.as_ref(), bot).await?;
        let org = self.org().await?;
        let manager = match manager.filter(|m| !m.trim().is_empty()) {
            Some(manager) => {
                rushdino_common::bot_identity::resolve(self.pool.as_ref(), manager).await?
            }
            None => org.main_id().to_owned(),
        };
        org.check_reports_to(&bot, &manager)?;
        let stored = (manager != org.main_id()).then_some(manager);
        let mut tx = self.pool.begin().await?;
        let res = sqlx::query("UPDATE bots SET reports_to = ?2 WHERE id = ?1")
            .bind(&bot)
            .bind(stored.as_deref())
            .execute(&mut *tx)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown agent: {bot}")));
        }
        rushdino_context::sync_bot_by_id_in(&mut tx, &bot).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn autopull_paused(&self, bot: &str) -> Result<bool> {
        let paused: Option<i64> =
            sqlx::query_scalar("SELECT autopull_paused FROM bots WHERE id = ?1")
                .bind(bot)
                .fetch_optional(self.pool.as_ref())
                .await?;
        Ok(paused.unwrap_or(0) != 0)
    }

    pub async fn set_autopull_paused(&self, bot: &str, paused: bool) -> Result<()> {
        let res =
            sqlx::query("UPDATE bots SET autopull_paused = ?2, autopull_streak = 0 WHERE id = ?1")
                .bind(bot)
                .bind(i64::from(paused))
                .execute(self.pool.as_ref())
                .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown agent: {bot}")));
        }
        Ok(())
    }

    pub async fn autopull_streak(&self, bot: &str) -> Result<i64> {
        let streak: Option<i64> =
            sqlx::query_scalar("SELECT autopull_streak FROM bots WHERE id = ?1")
                .bind(bot)
                .fetch_optional(self.pool.as_ref())
                .await?;
        Ok(streak.unwrap_or(0))
    }

    pub async fn bump_autopull_streak(&self, bot: &str) -> Result<()> {
        sqlx::query("UPDATE bots SET autopull_streak = autopull_streak + 1 WHERE id = ?1")
            .bind(bot)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    /// A person or a manager touched the bot's board, so its auto-pull run starts over.
    pub async fn reset_autopull_streak(&self, bot: &str) -> Result<()> {
        sqlx::query("UPDATE bots SET autopull_streak = 0 WHERE id = ?1 AND autopull_streak <> 0")
            .bind(bot)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "hierarchy_tests.rs"]
mod tests;
