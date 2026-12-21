//! Running one bot command without the OS shell guard: only when the command's own sandbox
//! cannot start inside the guard, and only after the operator allows it on a card the server
//! holds, in the chat the turn's work came from.

use crate::{
    caller::Turn,
    shell_runner::NESTED_SANDBOX,
    system_broker::{
        ApprovalKind, ApprovalMetadata, InputFieldOption, InputFieldSpec, InputFieldType,
        InputRequestKind, InputRequestSpec, InputRequestStatus, SharedUserInputBroker,
        ShellExecResult,
    },
    tool_contract::ToolContext,
};

/// The answer that lets one command run without the OS guard.
const RUN_ONCE: &str = "once";
const DONT_RUN: &str = "deny";
/// The longest command shown to the operator whole; a longer one is not offered.
pub(crate) const LIFT_GUARD_MAX_CHARS: usize = 4_000;

/// The question shown to the operator before `command` runs once without the OS guard.
fn lift_guard_spec(bot: &str, command: &str) -> InputRequestSpec {
    let who = if bot == "main" { "Main" } else { bot };
    let option = |label: &str, value: &str| InputFieldOption {
        label: label.to_owned(),
        value: value.to_owned(),
        ..Default::default()
    };
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: format!("Let {who} run this command without RushDino's shell guard?"),
        description: Some(format!(
            "The command tried to start its own macOS sandbox, which cannot start inside the \
             guard that keeps bots away from RushDino's credentials and database. Run once \
             without the guard, it can read and change everything your account can, those \
             included.\n\n{command}"
        )),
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
                option("Run it once without the guard", RUN_ONCE),
                option("Don't run it", DONT_RUN),
            ],
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    }
}

/// The output shows a command's own Seatbelt sandbox could not start inside the OS guard.
pub(crate) fn hit_nested_sandbox(result: &ShellExecResult) -> bool {
    [&result.stdout, &result.stderr]
        .iter()
        .any(|text| text.contains(NESTED_SANDBOX))
}

/// Asks the operator, in the chat the turn's work came from, whether `command` may run once
/// without the OS guard. `Err` holds why it may not, for the bot.
pub(crate) async fn ask_operator(
    operator: Option<&SharedUserInputBroker>,
    ctx: &ToolContext,
    command: &str,
) -> std::result::Result<(), String> {
    let Some(operator) = operator else {
        return Err("the operator cannot be asked from here".into());
    };
    if ctx.workspace_fenced {
        return Err("a Space turn must keep its write fence".into());
    }
    if ctx.turn == Turn::Background {
        return Err(
            "a background session cannot ask the operator to run it without the guard".into(),
        );
    }
    if crate::channel_turn::channel_of_context(ctx).is_some() {
        return Err(
            "a turn from an outside chat cannot ask the operator to run it without the guard"
                .into(),
        );
    }
    if command.chars().count() > LIFT_GUARD_MAX_CHARS {
        return Err(format!(
            "the command is too long to show the operator (over {LIFT_GUARD_MAX_CHARS} characters)"
        ));
    }
    let who = crate::user_input::bot_display_name(ctx).await;
    let spec = lift_guard_spec(&who, command);
    let approval = ApprovalMetadata {
        kind: ApprovalKind::ShellGuardLift,
        bot_name: who,
        summary: "Run one command without RushDino's OS shell guard".to_owned(),
        reason: Some(
            "The command tried to start its own macOS sandbox, which cannot nest inside the \
             runtime guard."
                .to_owned(),
        ),
        paths: Vec::new(),
        hosts: Vec::new(),
        command: Some(command.to_owned()),
        warning: Some(
            "Runs with your account's full local access for this command only.".to_owned(),
        ),
        scope_note: Some("Applies once; the next command returns to the shell guard.".to_owned()),
        field_name: "answer".to_owned(),
        allow_value: RUN_ONCE.to_owned(),
        allow_label: "Run once".to_owned(),
        allow_once_value: None,
        allow_once_label: None,
        deny_value: DONT_RUN.to_owned(),
        deny_label: "Deny".to_owned(),
    };
    let request = crate::user_input::approval_request_for(ctx, spec, approval)
        .map_err(|_| "this turn has no chat to ask the operator in".to_owned())?;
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
    if choice == RUN_ONCE {
        Ok(())
    } else {
        Err("the operator did not allow it to run without the guard; do not try to get around the guard another way".into())
    }
}
