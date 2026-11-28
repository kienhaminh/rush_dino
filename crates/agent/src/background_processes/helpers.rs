use regex::Regex;
use rushdino_common::{AppError, Result};

use crate::caller::Caller;

use super::types::Owner;

pub(super) fn belongs_to_mission(owner: Option<&Owner>, mission: &str) -> bool {
    owner.is_some_and(|owner| owner.mission.as_deref() == Some(mission))
}

/// An agent sees the processes it started; the operator sees all.
pub(super) fn visible(caller: Option<&Caller>, owner: Option<&Owner>) -> bool {
    let Some(caller) = caller else {
        return true;
    };
    let Some(owner) = owner else {
        return false;
    };
    owner.actor == caller.actor
}

pub(super) fn validate_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if valid && !name.starts_with("proc_") {
        return Ok(());
    }
    Err(AppError::Validation(
        "name must be 1 to 64 letters, digits, '.', '_' or '-', not starting with proc_".into(),
    ))
}

pub(super) fn compile(pattern: &str) -> Result<Regex> {
    regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .build()
        .map_err(|error| AppError::Validation(format!("invalid pattern {pattern:?}: {error}")))
}

/// The shell command `rushdino process start -- <words…>` runs: one word as it is, several
/// quoted so the shell sees the same words.
pub fn command_from_words(words: &[String]) -> String {
    match words {
        [one] => one.clone(),
        words => words
            .iter()
            .map(|word| shell_quote(word))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn shell_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Why `bash` should not run `command`: it backgrounds a process (a trailing `&`, `nohup`,
/// `disown`, `setsid`) that the call's process group would kill or that would escape every
/// stop; such a process belongs in `rushdino process start`.
pub fn backgrounding_hint(command: &str) -> Option<String> {
    let trimmed = command.trim_end();
    let trailing_ampersand = trimmed.ends_with('&') && !trimmed.ends_with("&&") && {
        let before = trimmed[..trimmed.len() - 1].trim_end();
        !before.ends_with(['>', '<', '|'])
    };
    let detaches = unquoted_words(command)
        .iter()
        .any(|word| matches!(word.as_str(), "nohup" | "disown" | "setsid"));
    if !trailing_ampersand && !detaches {
        return None;
    }
    Some(
        "This command backgrounds a process, which bash cannot keep: it is killed when the call \
         ends, or escapes every stop. Start long-running commands (dev servers, watchers, long \
         test runs) with the `background_process` tool (`action: \"start\"`, `name`, `command`), \
         then monitor or stop it with `action: \"wait\"`, `\"logs\"`, or `\"stop\"`."
            .to_owned(),
    )
}

/// The words of `command` outside quotes, split at blanks and shell operators.
fn unquoted_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, c) if c.is_whitespace() || ";&|()`".contains(c) => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            (None, c) => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}
