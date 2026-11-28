//! Shell commands an agent should not run without the user's OK.
//!
//! Best effort on the words of a command: it reads quoting, chaining and common wrappers, not what
//! a program does. A dangerous command it does not recognise runs.

mod parser;
mod rules;
mod scope;

pub use parser::has_shell_substitution;
pub use scope::WorkspaceScope;

use parser::{parse, Command};
use rules::{read_only, rule, sensitive, FETCHERS, INTERPRETERS, MAX_DEPTH};

/// Why running `command` needs the user's OK, or `None` when it does not.
pub fn dangerous(command: &str) -> Option<&'static str> {
    dangerous_in_scope(command, None)
}

/// Like [`dangerous`], allowing routine recursive cleanup strictly inside `scope.workspace` and
/// local git reset/clean/branch-delete inside a dedicated Build/Research worktree.
pub fn dangerous_in_scope(command: &str, scope: Option<WorkspaceScope<'_>>) -> Option<&'static str> {
    classify(command, 0, scope)
}

/// Whether `command` is only a few read-only programs, chained or piped, with nothing that writes a
/// file, runs another program or expands a substitution: safe to run without judging it.
pub fn plain(command: &str) -> bool {
    plain_with(command, read_only)
}

/// Whether `command` is plain and none of its programs reads a file's contents: safe to run
/// unjudged even where no fence keeps the runtime's credentials closed (ADR 0017).
pub fn plain_without_contents(command: &str) -> bool {
    plain_with(command, |name, args| {
        matches!(
            name,
            "cd" | "pwd"
                | "ls"
                | "stat"
                | "df"
                | "echo"
                | "printf"
                | "which"
                | "whoami"
                | "id"
                | "uname"
                | "basename"
                | "dirname"
                | "realpath"
                | "true"
                | "false"
        ) && read_only(name, args)
    })
}

fn plain_with(command: &str, allowed: impl Fn(&str, &[&str]) -> bool) -> bool {
    if ["$(", "`", "<(", ">("]
        .iter()
        .any(|text| command.contains(text))
    {
        return false;
    }
    parse(command).iter().all(|segment| {
        let mut words: Vec<&str> = Vec::new();
        let mut at = 0;
        while let Some(word) = segment.words.get(at).map(String::as_str) {
            at += 1;
            let target = segment.words.get(at).map(String::as_str);
            match word {
                "2>&1" | ">/dev/null" | "1>/dev/null" | "2>/dev/null" | "&>/dev/null" => {}
                ">" | "1>" | "2>" if target == Some("/dev/null") => at += 1,
                _ => words.push(word),
            }
        }
        if words.iter().any(|word| word.contains(['<', '>'])) {
            return false;
        }
        let Some((name, args)) = words.split_first() else {
            return true;
        };
        !name.contains(['/', '=']) && allowed(name, args)
    })
}

/// Whether `command` is one plain `rushdino process <action> ...` call: the server judges the
/// command a `process start` runs as it would judge the same command in `bash`, so the call
/// itself needs no judging (ADR 0060). Anything chained, substituted or redirected is not one.
pub fn background_process_control(command: &str) -> bool {
    if ["$(", "`", "<(", ">("]
        .iter()
        .any(|text| command.contains(text))
    {
        return false;
    }
    let segments = parse(command);
    let [segment] = segments.as_slice() else {
        return false;
    };
    let words = &segment.words;
    words.len() >= 3
        && words[0] == "rushdino"
        && matches!(words[1].as_str(), "process" | "processes")
        && !command.trim_end().ends_with('&')
        && !words.iter().any(|word| word.contains(['<', '>']))
}

pub(super) fn classify(
    command: &str,
    depth: u8,
    scope: Option<WorkspaceScope<'_>>,
) -> Option<&'static str> {
    if depth > MAX_DEPTH {
        return None;
    }
    let squeezed = command.to_ascii_lowercase().replace("<( ", "<(");
    if squeezed.contains("<(curl") || squeezed.contains("<(wget") {
        return Some("runs downloaded code");
    }
    let mut fetched = false;
    for segment in parse(command) {
        let program = Command::of(&segment.words);
        if !segment.piped {
            fetched = false;
        }
        if segment.piped && fetched && program.is_some_and(|c| INTERPRETERS.contains(&c.name)) {
            return Some("runs downloaded code");
        }
        fetched |= program.is_some_and(|c| FETCHERS.contains(&c.name));
        if let Some(reason) = program
            .and_then(|command| rule(&command, depth, scope))
            .or_else(|| sensitive(&segment.words))
        {
            return Some(reason);
        }
    }
    None
}

#[cfg(test)]
#[path = "shell_danger_tests.rs"]
mod tests;
