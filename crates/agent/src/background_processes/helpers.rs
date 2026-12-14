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
    let shell = without_literal_input(command);
    let command = shell.as_ref();
    let background_ampersand = has_unquoted_background_ampersand(command);
    let detaches = unquoted_words(command)
        .iter()
        .any(|word| matches!(word.as_str(), "nohup" | "disown" | "setsid"));
    if !background_ampersand && !detaches {
        return None;
    }
    Some("Use bash with process: { action: \"start\" } for long jobs. Remove shell backgrounding and use process actions to inspect or stop the job.".to_owned())
}

/// A simple leading quoted here-document feeds literal data to a command. Keep
/// checking the command and everything after its terminator. Leave ambiguous
/// headers (pipelines, substitutions, multiple redirects) to the normal scan.
fn without_literal_input(command: &str) -> std::borrow::Cow<'_, str> {
    let Some((header, body)) = command.split_once('\n') else {
        return command.into();
    };
    let Some((prefix, delimiter)) = header.split_once("<<") else {
        return command.into();
    };
    if !prefix
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" \t_./:->".contains(&b))
    {
        return command.into();
    }
    let delimiter = delimiter.trim_matches([' ', '\t']);
    let Some(marker) = delimiter
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    else {
        return command.into();
    };
    if marker.is_empty()
        || !marker
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return command.into();
    }
    let mut rest = body;
    for line in body.split_inclusive('\n') {
        rest = &rest[line.len()..];
        if line.strip_suffix('\n').unwrap_or(line) == marker {
            return format!("{header}\n{rest}").into();
        }
    }
    command.into()
}

/// Returns `true` if `command` contains an unquoted, unescaped backgrounding `&`
/// anywhere (including mid-command or multiline), excluding `&&`, `>&`, `<&`, `|&`, `&>`,
/// and shell comments.
fn has_unquoted_background_ampersand(command: &str) -> bool {
    let bytes = command.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut comment = false;
    for (i, &b) in bytes.iter().enumerate() {
        if comment {
            if b == b'\n' {
                comment = false;
            }
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, b) {
            (Some(b'\''), b'\'') => quote = None,
            (Some(b'\''), _) => {}
            (Some(b'"'), b'\\') => escaped = true,
            (Some(b'"'), b'"') => quote = None,
            (Some(b'"'), _) => {}
            (None, b'\\') => escaped = true,
            (None, b'\'') | (None, b'"') => quote = Some(b),
            (None, b'#')
                if i == 0
                    || bytes[i - 1].is_ascii_whitespace()
                    || b";&|()".contains(&bytes[i - 1]) =>
            {
                comment = true;
            }
            (None, b'&') => {
                let prev = i.checked_sub(1).and_then(|p| bytes.get(p).copied());
                let next = bytes.get(i + 1).copied();
                let non_background_op = matches!(prev, Some(b'&' | b'>' | b'<' | b'|'))
                    || matches!(next, Some(b'&' | b'>'));
                if !non_background_op {
                    return true;
                }
            }
            (None, _) | (Some(_), _) => {}
        }
    }
    false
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
