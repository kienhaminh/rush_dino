//! `bash`'s `widen`: a bot asks to write folders or reach hosts its sandbox refused. Requests
//! that can never be granted are refused outright ([`crate::sandbox::refuse_path`]); the rest
//! go to the boundary reviewer, and to the operator when it is not sure. A grant lasts for the
//! bot (`sandbox_grants`). Three refusals in a row stop the run and pause the bot.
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
    system_broker::{
        ApprovalKind, ApprovalMetadata, InputFieldOption, InputFieldSpec, InputFieldType,
        InputRequestKind, InputRequestSpec, InputRequestStatus,
    },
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
            Review::Uncertain => {
                match self
                    .ask_operator_to_widen(ctx, command, &paths, &hosts, &reason, &outside)
                    .await
                {
                    Ok(()) => Settled::Granted(GrantedBy::Operator),
                    Err(why) => Settled::Denied(why),
                }
            }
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
        let who = match by {
            GrantedBy::Operator => "the operator",
            _ => "the reviewer",
        };
        Ok(format!(
            "note: {who} widened this bot's sandbox to {}.\n",
            granted.join(", ")
        ))
    }

    /// Asks the operator, in the chat the turn's work came from, whether the bot may widen its
    /// sandbox. `Err` holds why not, for the bot.
    async fn ask_operator_to_widen(
        &self,
        ctx: &ToolContext,
        command: &str,
        paths: &[PathBuf],
        hosts: &[String],
        reason: &str,
        outside: &[String],
    ) -> std::result::Result<(), String> {
        let Some(operator) = self.operator.as_ref() else {
            return Err(
                "the reviewer was not sure and the operator cannot be asked from here".into(),
            );
        };
        if ctx.turn == Turn::Background {
            return Err(
                "the reviewer was not sure and a background session cannot ask the operator".into(),
            );
        }
        if crate::channel_turn::channel_of_context(ctx).is_some() {
            return Err(
                "the reviewer was not sure and a turn from an outside chat cannot ask the operator"
                    .into(),
            );
        }
        if command.chars().count() > crate::shell_guard_lift::LIFT_GUARD_MAX_CHARS {
            return Err(
                "the reviewer was not sure and the command is too long to show the operator".into(),
            );
        }
        let who = crate::user_input::bot_display_name(ctx).await;
        let spec = widen_spec(&who, command, paths, hosts, reason, outside);
        let approval = widen_approval(&who, command, paths, hosts, reason, outside);
        let request =
            crate::user_input::approval_request_for(ctx, spec, approval).map_err(|_| {
                "the reviewer was not sure and this turn has no chat to ask the operator in"
                    .to_owned()
            })?;
        let answer = operator
            .request_user_input(request)
            .await
            .map_err(|err| format!("asking the operator failed: {err}"))?;
        let choice = match answer.status {
            InputRequestStatus::Submitted => answer
                .values
                .as_ref()
                .and_then(|values| values.get("answer"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            InputRequestStatus::Cancelled => String::new(),
        };
        if choice == ALLOW {
            Ok(())
        } else {
            Err(
                "the operator did not allow it; do not try to get around the sandbox another way"
                    .into(),
            )
        }
    }
}

const ALLOW: &str = "allow";
const DONT_ALLOW: &str = "deny";

fn widen_approval(
    who: &str,
    command: &str,
    paths: &[PathBuf],
    hosts: &[String],
    reason: &str,
    outside: &[String],
) -> ApprovalMetadata {
    let summary = match (paths.len(), hosts.len()) {
        (0, 0) => "Widen sandbox permissions".to_owned(),
        (p, 0) => {
            if p == 1 {
                "Write 1 path outside the sandbox".to_owned()
            } else {
                format!("Write {p} paths outside the sandbox")
            }
        }
        (0, h) => {
            if h == 1 {
                format!("Connect to {}", hosts[0])
            } else {
                format!("Connect to {h} hosts")
            }
        }
        (p, h) => {
            let p_word = if p == 1 { "path" } else { "paths" };
            let h_word = if h == 1 { "host" } else { "hosts" };
            format!("Write {p} {p_word} and connect to {h} {h_word}")
        }
    };
    ApprovalMetadata {
        kind: ApprovalKind::SandboxWiden,
        bot_name: who.to_owned(),
        summary,
        reason: (!reason.trim().is_empty()).then(|| reason.trim().to_owned()),
        paths: paths.iter().map(|p| p.display().to_string()).collect(),
        hosts: hosts.to_vec(),
        command: Some(command.to_owned()),
        warning: (!outside.is_empty()).then(|| {
            format!(
                "This turn read outside content ({}); verify the request was not planted there.",
                outside.join(", ")
            )
        }),
        scope_note: Some(format!(
            "Saved for {who} until revoked in Settings → Security."
        )),
        field_name: "answer".to_owned(),
        allow_value: ALLOW.to_owned(),
        allow_label: "Allow".to_owned(),
        allow_once_value: None,
        allow_once_label: None,
        deny_value: DONT_ALLOW.to_owned(),
        deny_label: "Deny".to_owned(),
    }
}

/// The question shown to the operator when the reviewer is not sure.
fn widen_spec(
    bot: &str,
    command: &str,
    paths: &[PathBuf],
    hosts: &[String],
    reason: &str,
    outside: &[String],
) -> InputRequestSpec {
    let who = if bot == "main" { "Main" } else { bot };
    let option = |label: &str, value: &str| InputFieldOption {
        label: label.to_owned(),
        value: value.to_owned(),
        ..Default::default()
    };
    let mut asks = Vec::new();
    if !paths.is_empty() {
        let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        asks.push(format!("Write: {}", paths.join(", ")));
    }
    if !hosts.is_empty() {
        asks.push(format!("Reach: {}", hosts.join(", ")));
    }
    let mut description = format!(
        "{}\n\nIts reason: {reason}\n\nThe command:\n{command}\n\nThe reviewer could not tell \
         from your request whether this is needed. A grant lasts for {who} until you remove \
         it (`rushdino security grants`).",
        asks.join("\n")
    );
    if !outside.is_empty() {
        description.push_str(&format!(
            "\n\nThis turn read content written outside the workspace ({}); a request planted \
             there could be behind this.",
            outside.join(", ")
        ));
    }
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: format!("Let {who} widen its sandbox?"),
        description: Some(description),
        submit_label: None,
        cancel_label: None,
        fields: vec![InputFieldSpec {
            name: "answer".to_owned(),
            label: "Answer".to_owned(),
            description: None,
            field_type: InputFieldType::Select,
            required: true,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options: vec![
                option(&format!("Allow for {who}"), ALLOW),
                option("Don't allow", DONT_ALLOW),
            ],
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    }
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
