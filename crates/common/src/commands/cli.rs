//! Shared parsing for catalog CLI adapters. File access belongs to the calling adapter.
use super::{kebab, CommandContract, CommandError, PROTOCOL_VERSION};
use clap::{Arg, ArgAction, Command};
use serde_json::{json, Map, Value};
fn invalid(message: impl Into<String>) -> CommandError {
    CommandError::invalid(message)
}
const RESERVED_FLAGS: [&str; 5] = ["args-json", "args-file", "request-id", "task-id", "json"];

fn parser(contract: &CommandContract) -> Command {
    let mut command = Command::new(contract.id.clone())
        .no_binary_name(true)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .arg(
            Arg::new("args-file")
                .long("args-file")
                .num_args(1)
                .conflicts_with("args-json"),
        )
        .arg(Arg::new("args-json").long("args-json").num_args(1))
        .arg(Arg::new("request-id").long("request-id").num_args(1));
    if !contract.domain_owned() {
        command = command
            .arg(Arg::new("json").long("json").action(ArgAction::SetTrue))
            .arg(Arg::new("task-id").long("task-id").num_args(1));
    }
    for (name, kind, _) in contract.typed_flags() {
        let flag = contract.cli_flag(&name);
        if !RESERVED_FLAGS.contains(&flag.as_str()) {
            let arg = Arg::new(name).long(flag).num_args(1);
            command = command.arg(if kind == "array" {
                arg.action(ArgAction::Append)
            } else {
                arg
            });
        }
    }
    command
}

pub fn cli_request(
    contract: &CommandContract,
    flags: &[String],
    read_file: impl FnOnce(&str) -> Result<String, CommandError>,
    default_request_id: Option<&str>,
) -> Result<Value, CommandError> {
    let matches = parser(contract)
        .try_get_matches_from(flags)
        .map_err(|error| invalid(error.render().to_string().trim().to_owned()))?;
    let mut typed = Map::new();
    for (name, kind, _) in contract.typed_flags() {
        if kind == "array" {
            if let Some(values) = matches.get_many::<String>(&name) {
                typed.insert(
                    name,
                    Value::Array(values.cloned().map(Value::String).collect()),
                );
            }
            continue;
        }
        let Some(raw) = matches.try_get_one::<String>(&name).ok().flatten() else {
            continue;
        };
        let value = match kind.as_str() {
            "integer" => raw
                .parse::<i64>()
                .map(Value::from)
                .map_err(|_| invalid(format!("--{} expects an integer", kebab(&name))))?,
            "boolean" => raw
                .parse::<bool>()
                .map(Value::from)
                .map_err(|_| invalid(format!("--{} expects true or false", kebab(&name))))?,
            _ => Value::String(raw.clone()),
        };
        typed.insert(name, value);
    }
    let inline = matches.get_one::<String>("args-json");
    if inline.is_some() && !typed.is_empty() {
        return Err(invalid(
            "give arguments either as typed flags or --args-json, not both",
        ));
    }
    let arguments = match matches.get_one::<String>("args-file") {
        Some(_) if !typed.is_empty() => {
            return Err(invalid(
                "give arguments either as typed flags or --args-file, not both",
            ));
        }
        Some(path) => {
            let text = read_file(path)?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| invalid(format!("--args-file is not JSON: {error}")))?;
            if !value.is_object() {
                return Err(invalid("--args-file must contain a JSON object"));
            }
            value
        }
        None => match inline {
            Some(text) => {
                let value: Value = serde_json::from_str(text)
                    .map_err(|error| invalid(format!("--args-json is not JSON: {error}")))?;
                if !value.is_object() {
                    return Err(invalid("--args-json must contain a JSON object"));
                }
                value
            }
            None => Value::Object(typed),
        },
    };
    let request_id = matches
        .get_one::<String>("request-id")
        .cloned()
        .or_else(|| default_request_id.map(str::to_owned))
        .ok_or_else(|| invalid("--request-id is required for a command-task CLI call"))?;
    let mut request = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "commandId": contract.id,
        "contractVersion": contract.contract_version,
        "requestId": request_id,
        "arguments": contract.canonical_arguments(arguments),
    });
    if let Some(task_id) = matches.try_get_one::<String>("task-id").ok().flatten() {
        request["taskId"] = Value::String(task_id.clone());
    }
    Ok(request)
}

/// Shell words of `command`, or `None` when it uses anything beyond words and quotes.
pub fn split_cli_words(command: &str) -> Option<Vec<String>> {
    const SPECIAL: &str = "|&;<>()$`*?[]{}~#!\n";
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => words.extend(word.take()),
            '\'' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => current.push(c),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' => return None,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\') => current.push(c),
                            c => {
                                current.push('\\');
                                current.push(c);
                            }
                        },
                        c => current.push(c),
                    }
                }
            }
            '\\' => match chars.next()? {
                '\n' => return None,
                c => word.get_or_insert_with(String::new).push(c),
            },
            c if SPECIAL.contains(c) => return None,
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    Some(words)
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
