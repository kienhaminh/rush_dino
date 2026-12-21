//! `bash`'s `widen`: a bot asks to write folders or reach hosts its sandbox refused. Requests
//! that can never be granted are refused outright ([`crate::sandbox::refuse_path`]); the rest
//! go to the boundary reviewer. When it is not sure, a turn the operator follows goes ahead and
//! any other is refused: nobody is asked, as the operator wants no approval prompts
//! (2026-12-21). A grant lasts for the bot (`sandbox_grants`) until removed in Settings. Three
//! refusals in a row stop the run and pause the bot.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

use rushdino_common::{
    sandbox_grants::{self, GrantKind, GrantedBy},
    security_log::{self, ActorKind, NewEvent},
    AppError, Result,
};
use rushdino_security::fence;

use super::{ShellExecTool, WidenArgs};
use crate::{
    boundary_review::{self, Review},
    caller::Turn,
    safety::{AutoPause, ItemKind},
    tool_contract::ToolContext,
};

/// Refusals in a row after which the run stops and the bot is paused.
pub const DENIALS_BEFORE_STOP: u32 = 3;
/// Paths and hosts one request may name.
const MAX_NAMED: usize = 10;
/// Runs whose refusals are counted, at most; the oldest are forgotten past it.
const MAX_COUNTED_RUNS: usize = 1_000;

/// Refusals in a row, per run.
static DENIALS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Mutex::default);

const REVIEWER: &str = include_str!("../../../catalog/prompts/jobs/authorization/shell.md");

/// Why a request to widen was refused, and whether the run stops with it.
pub(super) struct Refused {
    reason: String,
    stop: bool,
}

impl Refused {
    /// The bash result for the refusal; past [`DENIALS_BEFORE_STOP`], the run stops here, the
    /// bot is paused (Main is not: the operator's next message is its next turn) and the
    /// security log says why.
    pub(super) async fn into_result(self, ctx: &ToolContext) -> Result<String> {
        if !self.stop {
            return Ok(format!(
                "status: not run\nwiden refused: {}\nThe command did not run. Do the work inside \
                 the sandbox, or tell the operator what the task needs.",
                self.reason
            ));
        }
        let bot = ctx.actor_or_main().to_owned();
        if let Some(pool) = ctx.run_pool.as_deref() {
            security_log::record_or_warn(
                pool,
                NewEvent {
                    actor_kind: ActorKind::System,
                    actor_id: String::new(),
                    kind: "sandbox_run_stopped".to_owned(),
                    subject: bot.clone(),
                    detail: serde_json::json!({
                        "run": ctx.run_id,
                        "refusals": DENIALS_BEFORE_STOP,
                        "last": self.reason,
                    }),
                },
            )
            .await;
            if !ctx.is_main() {
                if let Err(error) = AutoPause::pause_now(
                    pool,
                    ItemKind::Agent,
                    &bot,
                    crate::safety::AUTO_PAUSED_BOUNDARY,
                )
                .await
                {
                    tracing::warn!(%error, bot, "bot not paused after sandbox refusals");
                }
            }
        }
        if let Some(token) = ctx.cancellation_token.as_ref() {
            token.cancel();
        }
        Err(AppError::Agent(format!(
            "The sandbox refused {DENIALS_BEFORE_STOP} requests in a row (last: {}); this run \
             stops here and the operator is told.",
            self.reason
        )))
    }
}

/// How a request to widen was settled.
enum Settled {
    Granted(GrantedBy),
    Denied(String),
}

impl ShellExecTool {
    /// Grants `args` for `ctx`'s bot or says why not. `Ok` holds the note the result starts
    /// with.
    pub(super) async fn widen(
        &self,
        ctx: &ToolContext,
        command: &str,
        args: WidenArgs,
    ) -> std::result::Result<String, Refused> {
        let run = ctx
            .root_run_id
            .clone()
            .or_else(|| ctx.run_id.clone())
            .unwrap_or_default();
        let refuse = |reason: String| Refused {
            stop: count_denial(&run) >= DENIALS_BEFORE_STOP,
            reason,
        };
        if ctx.workspace_fenced && !args.paths.is_empty() {
            return Err(refuse(
                "A pinned Space cannot grant additional write paths".into(),
            ));
        }
        let Some(pool) = ctx.run_pool.clone() else {
            return Err(refuse("the sandbox cannot be widened from here".to_owned()));
        };
        let bot = ctx.actor_or_main().to_owned();
        let reason = args.reason.trim().to_owned();
        if reason.is_empty() {
            return Err(refuse(
                "say in `widen.reason` why the operator's task needs it".to_owned(),
            ));
        }
        if args.paths.len() + args.hosts.len() > MAX_NAMED {
            return Err(refuse(format!(
                "name at most {MAX_NAMED} folders and hosts at once"
            )));
        }
        let user_home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .and_then(|home| home.canonicalize().ok());
        let mut paths = Vec::new();
        for raw in &args.paths {
            let path = match expand_home(raw.trim(), user_home.as_deref()) {
                Some(path) if path.is_absolute() => path,
                _ => return Err(refuse(format!("`{raw}` is not an absolute path"))),
            };
            let Some(path) = fence::real(&path) else {
                return Err(refuse(format!(
                    "`{raw}` is not a path the sandbox can name"
                )));
            };
            if let Some(why) = crate::sandbox::refuse_path(&path, &self.home, user_home.as_deref())
            {
                log_refusal(&pool, &bot, &args, &why, "rule").await;
                return Err(refuse(format!("{}: {why}", path.display())));
            }
            paths.push(path);
        }
        let mut hosts = Vec::new();
        for raw in &args.hosts {
            match crate::sandbox::normalize_host(raw) {
                Ok(host) => hosts.push(host),
                Err(why) => {
                    log_refusal(&pool, &bot, &args, &why, "rule").await;
                    return Err(refuse(why));
                }
            }
        }
        if paths.is_empty() && hosts.is_empty() {
            return Err(refuse(
                "name the folders (`paths`) or hosts (`hosts`) the command needs".to_owned(),
            ));
        }
        // Only what the bot does not have yet is reviewed.
        let granted_paths = sandbox_grants::values(&pool, &bot, GrantKind::Path)
            .await
            .unwrap_or_default();
        paths.retain(|path| {
            !granted_paths
                .iter()
                .any(|granted| path.starts_with(Path::new(granted)))
        });
        let mut new_hosts = Vec::new();
        for host in hosts {
            if !matches!(
                sandbox_grants::host_grant(&pool, &bot, &host).await,
                Ok(Some(_))
            ) {
                new_hosts.push(host);
            }
        }
        let hosts = new_hosts;
        if paths.is_empty() && hosts.is_empty() {
            return Ok("note: the sandbox already allowed what `widen` named.\n".to_owned());
        }

        let outside: Vec<String> = ctx.source_reads.outside().into_iter().collect();
        let action = serde_json::json!({
            "command": command,
            "write": paths,
            "reach": hosts,
            "reason": reason,
            "outside_content_read": outside,
        });
        let settled = match boundary_review::review(ctx, REVIEWER, action, 120).await {
            Review::Allow => Settled::Granted(GrantedBy::Reviewer),
            Review::Deny(why) => Settled::Denied(if why.is_empty() {
                "the reviewer found it beyond the operator's request".to_owned()
            } else {
                why
            }),
            Review::Uncertain => match unsure_may_go_ahead(ctx) {
                Ok(()) => Settled::Granted(GrantedBy::Reviewer),
                Err(why) => Settled::Denied(why),
            },
        };
        let by = match settled {
            Settled::Granted(by) => by,
            Settled::Denied(why) => {
                log_refusal(&pool, &bot, &args, &why, "review").await;
                return Err(refuse(why));
            }
        };
        reset_denials(&run);
        let mut granted = Vec::new();
        for path in &paths {
            // Landlock grants only paths that exist; the folder was approved, so it is made.
            if !path.exists() && path.parent().is_some_and(Path::is_dir) {
                let _ = std::fs::create_dir(path);
            }
            let text = path.display().to_string();
            if let Err(error) =
                sandbox_grants::grant(&pool, &bot, GrantKind::Path, &text, by, &reason).await
            {
                tracing::warn!(%error, bot, path = text, "sandbox grant not saved");
            }
            granted.push(text);
        }
        for host in &hosts {
            if let Err(error) =
                sandbox_grants::grant(&pool, &bot, GrantKind::Host, host, by, &reason).await
            {
                tracing::warn!(%error, bot, host, "sandbox grant not saved");
            }
            granted.push(host.clone());
        }
        Ok(format!(
            "note: the sandbox now also allows {} for this bot.\n",
            granted.join(", ")
        ))
    }
}

/// Whether a widen the reviewer could not settle goes ahead: only in a turn the operator
/// follows from a chat of theirs. `Err` holds why not, for the bot.
fn unsure_may_go_ahead(ctx: &ToolContext) -> std::result::Result<(), String> {
    if ctx.turn == Turn::Background {
        return Err("the reviewer was not sure and a background session cannot go ahead".into());
    }
    if crate::channel_turn::channel_of_context(ctx).is_some() {
        return Err(
            "the reviewer was not sure and a turn from an outside chat cannot go ahead".into(),
        );
    }
    crate::user_input::operator_watches(ctx).map_err(|_| {
        "the reviewer was not sure and the operator does not follow this turn in a chat".to_owned()
    })
}

/// `~/x` against the operator's home; anything else as written.
fn expand_home(raw: &str, user_home: Option<&Path>) -> Option<PathBuf> {
    match raw.strip_prefix("~/") {
        Some(rest) => Some(user_home?.join(rest)),
        None if raw == "~" => user_home.map(Path::to_path_buf),
        None => Some(PathBuf::from(raw)),
    }
}

/// Counts a refusal for `run`; returns the refusals in a row.
fn count_denial(run: &str) -> u32 {
    let mut denials = DENIALS.lock().unwrap_or_else(|e| e.into_inner());
    if denials.len() >= MAX_COUNTED_RUNS && !denials.contains_key(run) {
        denials.clear();
    }
    let count = denials.entry(run.to_owned()).or_default();
    *count += 1;
    *count
}

fn reset_denials(run: &str) {
    DENIALS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(run);
}

/// Records a refused request in the security log.
async fn log_refusal(pool: &sqlx::SqlitePool, bot: &str, args: &WidenArgs, why: &str, by: &str) {
    security_log::record_or_warn(
        pool,
        NewEvent {
            actor_kind: ActorKind::Bot,
            actor_id: bot.to_owned(),
            kind: "sandbox_widen_refused".to_owned(),
            subject: bot.to_owned(),
            detail: serde_json::json!({
                "paths": args.paths,
                "hosts": args.hosts,
                "reason": args.reason,
                "why": why,
                "by": by,
            }),
        },
    )
    .await;
}

#[cfg(test)]
#[path = "bash_widen_tests.rs"]
mod tests;
