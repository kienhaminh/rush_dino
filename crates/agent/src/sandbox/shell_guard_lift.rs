//! Running one bot command without the OS shell guard: only when the command's own sandbox
//! cannot start inside the guard, outside a Space's write fence, and only when the boundary
//! reviewer does not find it beyond the operator's request. Nobody is asked: the operator wants
//! no approval prompts (2026-12-21).

use crate::{
    boundary_review::{self, Review},
    shell_runner::NESTED_SANDBOX,
    system_broker::ShellExecResult,
    tool_contract::ToolContext,
};

/// The longest command the reviewer sees whole; a longer one does not run without the guard.
pub(crate) const LIFT_GUARD_MAX_CHARS: usize = 4_000;

const REVIEWER: &str = include_str!("../../../catalog/prompts/jobs/authorization/shell-guard.md");

/// The output shows a command's own Seatbelt sandbox could not start inside the OS guard.
pub(crate) fn hit_nested_sandbox(result: &ShellExecResult) -> bool {
    [&result.stdout, &result.stderr]
        .iter()
        .any(|text| text.contains(NESTED_SANDBOX))
}

/// Whether `command` may run once without the OS guard. `Err` holds why it may not, for the
/// bot.
pub(crate) async fn review_lift(
    ctx: &ToolContext,
    command: &str,
) -> std::result::Result<(), String> {
    if ctx.is_workspace_fenced() || ctx.is_desktop_space() {
        return Err("a Space turn must keep its write fence".into());
    }
    if boundary_review::from_outsider(ctx).await {
        return Err(
            "in an outside chat only the operator's own message can run it without the guard"
                .into(),
        );
    }
    if command.chars().count() > LIFT_GUARD_MAX_CHARS {
        return Err(format!(
            "the command is too long to review (over {LIFT_GUARD_MAX_CHARS} characters)"
        ));
    }
    let outside: Vec<String> = ctx.source_reads.outside().into_iter().collect();
    let action = serde_json::json!({
        "command": command,
        "outside_content_read": outside,
    });
    match boundary_review::review(ctx, REVIEWER, action, 120).await {
        Review::Deny(why) => Err(if why.is_empty() {
            "the reviewer found it beyond the operator's request; do not try to get around the guard another way".to_owned()
        } else {
            format!("{why}; do not try to get around the guard another way")
        }),
        Review::Allow | Review::Uncertain => Ok(()),
    }
}
