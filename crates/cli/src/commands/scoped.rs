//! `rushdino <scope> <action>`: documented commands generated from the
//! compiled contract catalog. Stdout carries exactly one result envelope.

use rushdino_common::commands::{
    Catalog, CommandContract, CommandError, CommandRequest, CommandResult, ErrorCode,
};
use serde_json::Value;

use crate::{
    api_client::ApiClient,
    journal::{self, Recorded},
};

/// True when the arguments name a documented command, or a scope no other command owns.
/// `rushdino agent` and `rushdino run` are shared: their catalog actions run here, and the rest go
/// to the CLI's own commands.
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
const SHARED_SCOPES: [&str; 2] = ["agent", "run"];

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
    let parsed: CommandRequest =
        serde_json::from_value(request.clone()).expect("built request parses");
    let route = "/api/commands/v1/invoke";
    if contract.domain_owned()
        && contract.effects == [rushdino_common::commands::Effect::Observation]
    {
        return emit(send(contract, &request, route).await);
    }
    let journal_root = rushdino_common::init::default_home_dir();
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
    emit(send(contract, &request, route).await)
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

async fn send(contract: &CommandContract, request: &Value, route: &str) -> CommandResult {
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
