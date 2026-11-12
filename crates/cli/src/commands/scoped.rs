//! `rushdino <scope> <action>`: documented commands generated from the
//! compiled contract catalog. Stdout carries exactly one result envelope.
use std::path::PathBuf;

use rushdino_common::commands::{
    Catalog, CommandContract, CommandError, CommandRequest, CommandResult, ErrorCode,
};
use serde_json::Value;

use rushdino_supervisor::channel::CHANNEL_ENV;
#[cfg(unix)]
use rushdino_supervisor::channel::{REPLY_MAX, REQUEST_MAX};

use crate::{
    api_client::ApiClient,
    journal::{self, Recorded},
};

const TASK_STATE_ENV: &str = "RUSHDINO_TASK_STATE_DIR";

/// True when the arguments name a documented command, or a scope no other command owns.
/// `rushdino project` and `rushdino agent` are shared: their catalog actions (`project list`,
/// `project get`, `project folder ...`, `agent run`) run here, and the rest go to the CLI's own
/// `project` and `agent` commands.
pub fn handles(args: &[String]) -> bool {
    let Some(word) = args.get(1) else {
        return false;
    };
    let catalog = Catalog::compiled();
    let in_scope: Vec<&CommandContract> = catalog
        .commands
        .iter()
        .filter(|contract| &contract.scope == word)
        .collect();
    if in_scope.is_empty() {
        return false;
    }
    if !SHARED_SCOPES.contains(&word.as_str()) {
        return true;
    }
    let words: Vec<&str> = args[2..]
        .iter()
        .map(String::as_str)
        .take_while(|a| !a.starts_with('-'))
        .collect();
    words.is_empty() && word == "run"
        || in_scope
            .iter()
            .any(|contract| args[1..].starts_with(&contract.cli_words()))
}

/// Scopes that also name a domain command of the CLI.
const SHARED_SCOPES: [&str; 3] = ["project", "agent", "run"];

pub async fn run(args: Vec<String>) -> i32 {
    let catalog = Catalog::compiled();
    let scope_id = &args[1];
    let scope = catalog.scope(scope_id).expect("handled scope is declared");
    let commands: Vec<&CommandContract> = catalog
        .commands
        .iter()
        .filter(|contract| &contract.scope == scope_id)
        .collect();
    let words: Vec<&String> = args[2..]
        .iter()
        .take_while(|a| !a.starts_with('-'))
        .collect();
    if words.is_empty() {
        if args[2..].iter().any(|a| a == "--help" || a == "-h") {
            print!("{}", scope.help(&commands));
            return 0;
        }
        return emit(local_failure(
            None,
            invalid(format!("missing action for scope {scope_id}")),
        ));
    }
    let id = format!(
        "{scope_id}.{}",
        words
            .iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join(".")
    );
    let Some(contract) = commands
        .iter()
        .filter(|contract| args[1..].starts_with(&contract.cli_words()))
        .max_by_key(|contract| contract.cli_words().len())
    else {
        return emit(local_failure(
            None,
            CommandError::new(ErrorCode::UnknownCommand, format!("unknown command {id}")),
        ));
    };
    let flags = &args[1 + contract.cli_words().len()..];
    if flags.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", contract.help());
        return 0;
    }
    let request = match build_request(contract, flags) {
        Ok(request) => request,
        Err(error) => {
            let mut result = local_failure(Some(contract), error);
            result.request_id = flags.iter().enumerate().find_map(|(index, flag)| {
                flag.strip_prefix("--request-id=")
                    .map(str::to_owned)
                    .or_else(|| {
                        (flag == "--request-id")
                            .then(|| flags.get(index + 1).cloned())
                            .flatten()
                    })
            });
            return emit(result);
        }
    };
    let task_channel = std::env::var(CHANNEL_ENV)
        .ok()
        .and_then(|fd| fd.parse::<i32>().ok());
    let parsed: CommandRequest =
        serde_json::from_value(request.clone()).expect("built request parses");
    let route = if contract.id == "exec.task" && parsed.task_id.is_none() {
        "/api/commands/v1/tasks"
    } else {
        "/api/commands/v1/invoke"
    };
    if contract.domain_owned()
        && contract.effects == [rushdino_common::commands::Effect::Observation]
    {
        return emit(send(contract, &request, route, task_channel).await);
    }
    let journal_root = match &task_channel {
        Some(_) => match std::env::var(TASK_STATE_ENV) {
            Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => {
                return emit(local_failure(
                    Some(contract),
                    invalid(format!(
                        "task mode needs {TASK_STATE_ENV} for its private request journal"
                    )),
                ));
            }
        },
        None => rushdino_common::init::default_home_dir(),
    };
    let request_id = parsed.request_id.clone();
    match journal::record(&journal_root, &parsed, route) {
        Ok(Recorded::New) => eprintln!("rushdino: {} request {request_id}", contract.id),
        Ok(Recorded::Retry) => eprintln!(
            "rushdino: {} request {request_id} (retrying the journaled request)",
            contract.id
        ),
        Err(error) => {
            return emit(CommandResult::failed(
                Some(contract.id.clone()),
                Some(contract.contract_version),
                Some(request_id),
                error,
            ));
        }
    }
    emit(send(contract, &request, route, task_channel).await)
}

fn invalid(message: impl Into<String>) -> CommandError {
    CommandError::invalid(message)
}

fn build_request(contract: &CommandContract, flags: &[String]) -> Result<Value, CommandError> {
    rushdino_common::commands::cli_request(
        contract,
        flags,
        |path| {
            std::fs::read_to_string(path)
                .map_err(|error| invalid(format!("cannot read --args-file: {error}")))
        },
        Some(&uuid::Uuid::new_v4().to_string()),
    )
}

fn local_failure(contract: Option<&CommandContract>, error: CommandError) -> CommandResult {
    CommandResult::failed(
        contract.map(|c| c.id.clone()),
        contract.map(|c| c.contract_version),
        None,
        error,
    )
}

/// Task mode: one request over the inherited task channel, which is bound
/// to the domain's task; no credential or operator secret is read.
#[cfg(unix)]
fn send_in_domain(channel: i32, request: &Value) -> std::io::Result<Option<CommandResult>> {
    let mut stream = rushdino_supervisor::channel::dial(channel)?;
    rushdino_supervisor::channel::write_frame(&mut stream, request, REQUEST_MAX)?;
    let reply = rushdino_supervisor::channel::read_frame(&mut stream, REPLY_MAX)?;
    Ok(reply.and_then(|reply| serde_json::from_value(reply).ok()))
}

#[cfg(windows)]
fn send_in_domain(_channel: i32, _request: &Value) -> std::io::Result<Option<CommandResult>> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "task IPC is unavailable on Windows",
    ))
}

async fn send(
    contract: &CommandContract,
    request: &Value,
    route: &str,
    task_channel: Option<i32>,
) -> CommandResult {
    let request_id = request["requestId"].as_str().map(str::to_owned);
    let failure = |mut error: CommandError| {
        if contract.domain_owned() && error.code == ErrorCode::TransportUnavailable {
            error.recovery = rushdino_common::commands::Recovery::InspectState;
            error.details =
                serde_json::json!({"requestId":request_id, "id":request["arguments"].get("id")});
        }
        CommandResult::failed(
            Some(contract.id.clone()),
            Some(contract.contract_version),
            request_id.clone(),
            error,
        )
    };
    if let Some(channel) = task_channel {
        let request = request.clone();
        let sent = tokio::task::spawn_blocking(move || send_in_domain(channel, &request)).await;
        return match sent {
            Ok(Ok(Some(result))) => result,
            _ => failure(CommandError::new(
                ErrorCode::TransportUnavailable,
                "outcome unknown: the task channel gave no reply",
            )),
        };
    }
    let client = match ApiClient::try_new() {
        Ok(client) => client,
        Err(error) => {
            return failure(CommandError::new(
                ErrorCode::TransportUnavailable,
                format!("cannot reach the runtime: {error}"),
            ));
        }
    };
    let body = serde_json::to_vec(request).expect("request serializes");
    match client.send(reqwest::Method::POST, route, Some(body)).await {
        Err(error) => failure(CommandError::new(
            ErrorCode::TransportUnavailable,
            format!("outcome unknown: {error}"),
        )),
        Ok((status, text)) => match serde_json::from_str::<CommandResult>(&text) {
            Ok(result) => result,
            Err(_) => {
                eprintln!(
                    "rushdino: HTTP {status}: {}",
                    text.chars().take(200).collect::<String>()
                );
                let code = if status == 401 || status == 403 {
                    ErrorCode::Unauthenticated
                } else {
                    ErrorCode::TransportUnavailable
                };
                failure(CommandError::new(
                    code,
                    format!("runtime answered HTTP {status} without an envelope"),
                ))
            }
        },
    }
}

fn emit(result: CommandResult) -> i32 {
    if let Some(error) = &result.error {
        let code = serde_json::to_value(error.code).unwrap_or_default();
        eprintln!(
            "rushdino: {}: {}",
            code.as_str().unwrap_or("error"),
            error.message
        );
    }
    println!(
        "{}",
        serde_json::to_string(&result).expect("envelope serializes")
    );
    result.exit_code()
}
