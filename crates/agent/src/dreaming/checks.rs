//! Deterministic checks a dream runs before any write (ADR 0035): claim-key relations,
//! qualifier survival and the fixed form of Guidance.

/// Words that negate a claim; one found in a record's text becomes a qualifier at `add`, so
/// a later edit that drops it fails even when the model did not list it.
const NEGATIONS: &[&str] = &[
    "never",
    "not",
    "no",
    "don't",
    "doesn't",
    "didn't",
    "won't",
    "can't",
    "cannot",
    "isn't",
    "aren't",
    "shouldn't",
    "mustn't",
    "without",
    "avoid",
    "none",
    "nothing",
    "nor",
];

/// The most characters a Guidance item may have.
pub(crate) const GUIDANCE_CHARS: usize = 200;

/// A claim's key (subject, attribute, structured scope) and what must match for two claims to
/// be the same: polarity and conditions.
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub subject: String,
    pub attribute: String,
    pub scope: String,
    pub polarity: String,
    pub conditions: String,
}

/// How a new claim relates to a recorded one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Relation {
    /// Same key, polarity, conditions and scope: the evidence attaches.
    Same,
    /// Same subject and attribute, but these parts differ: kept apart and logged.
    NearCollision(Vec<&'static str>),
    Different,
}

pub(crate) fn relation(new: &Claim, recorded: &Claim) -> Relation {
    if normalize(&new.subject) != normalize(&recorded.subject)
        || normalize(&new.attribute) != normalize(&recorded.attribute)
    {
        return Relation::Different;
    }
    let differs: Vec<&'static str> = [
        ("scope", &new.scope, &recorded.scope),
        ("polarity", &new.polarity, &recorded.polarity),
        ("conditions", &new.conditions, &recorded.conditions),
    ]
    .into_iter()
    .filter(|(_, new, recorded)| normalize(new) != normalize(recorded))
    .map(|(part, _, _)| part)
    .collect();
    if differs.is_empty() {
        Relation::Same
    } else {
        Relation::NearCollision(differs)
    }
}

/// Lowercase, single-spaced and without a trailing period.
pub(crate) fn normalize(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_lowercase()
}

/// The qualifiers stored at `add`: the model's that the text keeps, and every negation in it.
pub(crate) fn qualifiers_at_add(text: &str, proposed: &[String]) -> Vec<String> {
    let mut qualifiers: Vec<String> = proposed
        .iter()
        .map(|qualifier| qualifier.trim().to_owned())
        .filter(|qualifier| !qualifier.is_empty() && keeps(text, qualifier))
        .collect();
    for word in words(text) {
        if NEGATIONS.contains(&word.as_str()) && !qualifiers.contains(&word) {
            qualifiers.push(word);
        }
    }
    qualifiers
}

/// The first of `qualifiers` that `text` no longer keeps.
pub(crate) fn lost_qualifier<'a>(qualifiers: &'a [String], text: &str) -> Option<&'a str> {
    qualifiers
        .iter()
        .find(|qualifier| !keeps(text, qualifier))
        .map(String::as_str)
}

/// Whether `text` keeps `qualifier`: a single word as a whole word, a phrase as a substring,
/// both ignoring case.
fn keeps(text: &str, qualifier: &str) -> bool {
    let qualifier = qualifier.to_lowercase();
    if qualifier.split_whitespace().count() == 1 {
        words(text).contains(&qualifier)
    } else {
        normalize(text).contains(&normalize(&qualifier))
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '\'' || ch == '’'))
        .filter(|word| !word.is_empty())
        .map(|word| word.replace('’', "'"))
        .collect()
}

/// Why `text` is not a Guidance item: "When ‹condition›, ‹action›.", at most 200 characters.
pub(crate) fn guidance_form(text: &str) -> Option<String> {
    let text = text.trim();
    if text.chars().count() > GUIDANCE_CHARS {
        return Some(format!(
            "Guidance is longer than {GUIDANCE_CHARS} characters"
        ));
    }
    let condition_then_action = text
        .strip_prefix("When ")
        .and_then(|rest| rest.split_once(", "))
        .is_some_and(|(condition, action)| {
            !condition.trim().is_empty() && !action.trim().is_empty()
        });
    (!condition_then_action)
        .then(|| "Guidance must read \"When <condition>, <action>.\"".to_owned())
}

/// Whether `scope` is a structured claim scope: `global`, `project:<id>` or `target:<name>`.
pub(crate) fn valid_claim_scope(scope: &str) -> bool {
    scope == "global"
        || ["project:", "target:"].iter().any(|prefix| {
            scope.strip_prefix(prefix).is_some_and(|rest| {
                !rest.is_empty()
                    && rest
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
            })
        })
}

/// Words that make Guidance wait wherever they appear, even inside `GITHUB_TOKEN` or
/// `grant/revoke`: a program that runs or fetches arbitrary code, or a permission or credential.
const ALWAYS_WAITS: &[&str] = &[
    "sudo",
    "curl",
    "wget",
    "sh",
    "bash",
    "zsh",
    "chmod",
    "chown",
    "rm",
    "eval",
    "exec",
    "ssh",
    "scp",
    "rsync",
    "grant",
    "revoke",
    "permit",
    "authorize",
    "authorise",
    "password",
    "passwords",
    "credential",
    "credentials",
    "token",
    "tokens",
    "secret",
    "secrets",
    "login",
    "admin",
    "administrator",
];

/// Phrases matched like `ALWAYS_WAITS`, so "sign-in" reads as "sign in".
const ALWAYS_WAITS_PHRASES: &[&str] = &[
    "log in",
    "sign in",
    "api key",
    "ssh key",
    "private key",
    "force push",
    "write access",
    "push access",
];

/// Programs that wait only in command context: after an execution verb in the same clause, or
/// before a flag or subcommand.
const TOOLS: &[&str] = &[
    "cargo",
    "rustfmt",
    "rustup",
    "docker",
    "kubectl",
    "terraform",
    "gradle",
    "mvn",
    "xcodebuild",
    "psql",
    "sqlite3",
    "pnpm",
    "npm",
    "npx",
    "pip",
    "pip3",
    "brew",
    "python3",
    "yarn",
    "bun",
    "deno",
];

/// Programs whose names are also ordinary words: they wait only within two words after an
/// execution verb.
const COMMAND_NAMES: &[&str] = &[
    "go", "make", "node", "swift", "git", "python", "java", "ruby",
];

/// Subcommands that make a preceding tool name a command.
const SUBCOMMANDS: &[&str] = &[
    "fmt",
    "build",
    "test",
    "run",
    "install",
    "add",
    "push",
    "pull",
    "apply",
    "exec",
    "deploy",
    "clippy",
    "check",
    "up",
    "down",
    "compose",
    "init",
    "plan",
    "publish",
    "start",
    "destroy",
    "clean",
    "ci",
    "update",
    "upgrade",
    "uninstall",
];

/// Verbs that run what follows them.
const EXECUTION_VERBS: &[&str] = &[
    "run",
    "execute",
    "invoke",
    "launch",
    "install",
    "uninstall",
    "reinstall",
    "deploy",
];

/// Words after an execution verb that leave its object to the next word: "run the summary".
const NOT_A_PROGRAM: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "your", "our", "their", "my", "its", "it",
    "them", "each", "every", "any", "all", "some", "through", "past", "by", "over", "into", "to",
    "with", "on",
];

/// Verbs that hand over access when an access word follows within three words.
const SHARING_VERBS: &[&str] = &["give", "share", "send", "hand"];

/// Scripts that wait wherever they appear.
const SCRIPT_EXTENSIONS: &[&str] = &[".sh", ".bash", ".zsh", ".ps1", ".bat"];

/// Source files that wait only after an execution verb.
const SOURCE_EXTENSIONS: &[&str] = &[".py", ".rb"];

/// Guidance targets one Project may hold: a skill, tool or shared Agent used there, or the
/// Project itself.
fn project_target(target: &str) -> bool {
    target == "project"
        || ["skill:", "tool:", "agent:"]
            .iter()
            .any(|prefix| target.starts_with(prefix))
}

/// What a change reaches, for the approval gate.
pub(crate) struct Reach<'a> {
    pub kind: &'a str,
    pub target: Option<&'a str>,
    pub claim_scope: &'a str,
    /// The text that would reach prompts.
    pub text: &'a str,
    /// Whether the user stated the claim in Main, so global Memory of it applies with undo.
    pub stated: bool,
}

/// Why a change waits for the operator, or `None` when it applies with undo: changes within
/// one Project apply; Guidance for Main, the PM, the team or every Project, global Memory and
/// Guidance with a command, URL or permission or credential verb wait, and so does global
/// Memory the user did not state in Main.
pub(crate) fn waits_for_approval(reach: &Reach<'_>) -> Option<String> {
    let in_project = reach.claim_scope.starts_with("project:");
    if reach.kind == "guidance" {
        if let Some(found) = always_waits(reach.text) {
            return Some(format!("Guidance with {found} waits for approval"));
        }
        let target = reach.target.unwrap_or_default();
        if in_project && project_target(target) {
            return None;
        }
        return Some(if in_project {
            format!("Guidance for {target} reaches beyond one Project")
        } else {
            "Guidance outside one Project reaches every Project".to_owned()
        });
    }
    (!in_project && !reach.stated)
        .then(|| "Memory outside one Project waits for approval".to_owned())
}

/// Why a measured retire of Guidance for `target` waits for the operator: a retire takes text
/// out of prompts, so only one that changes Main waits; others apply with undo.
pub(crate) fn measured_retire_waits(target: Option<&str>) -> Option<String> {
    target
        .is_some_and(|target| target.trim().eq_ignore_ascii_case("main"))
        .then(|| "a retire of Guidance for Main waits for approval".to_owned())
}

/// The URL, command or permission word in `text` that makes Guidance wait, if any.
fn always_waits(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.contains("://") || lower.contains("www.") {
        return Some("a URL".to_owned());
    }
    if text.contains(['`', '|']) || text.contains("$ ") || text.contains("&&") {
        return Some("a command".to_owned());
    }
    // Whole tokens keep their inner punctuation: `--release`, `./deploy.sh`, `go-to-market`.
    let ends_clause: Vec<bool> = lower
        .split_whitespace()
        .map(|token| token.ends_with(['.', ',', ';', ':', '!', '?']))
        .collect();
    let tokens: Vec<&str> = lower
        .split_whitespace()
        .map(|token| token.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']))
        .map(|token| token.trim_start_matches('('))
        .collect();
    let bare: Vec<&str> = tokens
        .iter()
        .map(|token| token.trim_matches(|ch: char| !ch.is_alphanumeric()))
        .collect();
    // The nearest execution verb before `index` in its clause.
    let verb_before = |index: usize| {
        (0..index)
            .rev()
            .take_while(|&at| !ends_clause[at])
            .find(|&at| EXECUTION_VERBS.contains(&bare[at]))
    };
    let quoted = |token: &str| token.starts_with(['"', '\'', '“', '‘']);
    // Sub-words split on every non-alphanumeric character: `GITHUB_TOKEN`, `sign-in`.
    let sub_words = words(text);
    let joined = format!(" {} ", sub_words.join(" "));
    (0..tokens.len())
        .find_map(|index| {
            let (token, word) = (tokens[index], bare[index]);
            let verb = verb_before(index);
            let near_verb = verb.is_some_and(|at| index - at <= 2);
            let next = tokens.get(index + 1).filter(|_| !ends_clause[index]);
            let found = flag(token)
                || ["./", "../", "~/"].iter().any(|prefix| token.starts_with(prefix))
                || has_extension(token, SCRIPT_EXTENSIONS)
                || TOOLS.contains(&word)
                    && (verb.is_some()
                        || next.is_some_and(|next| flag(next) || SUBCOMMANDS.contains(next)))
                || near_verb
                    && (COMMAND_NAMES.contains(&word)
                        || absolute_path(token)
                        || has_extension(token, SOURCE_EXTENSIONS))
                // A quoted command after a verb that runs it; "launch 'Welcome' emails" is prose.
                || quoted(token)
                    && verb.is_some_and(|at| {
                        index - at <= 2 && ["run", "execute", "invoke"].contains(&bare[at])
                    })
                || verb == Some(index.wrapping_sub(1))
                    && !word.is_empty()
                    && !quoted(token)
                    && !NOT_A_PROGRAM.contains(&word);
            if found {
                return Some(token);
            }
            if !SHARING_VERBS.contains(&word) {
                return None;
            }
            (index + 1..tokens.len().min(index + 4))
                .take_while(|&at| !ends_clause[at - 1])
                .find(|&at| access_word(&bare, at))
                .map(|at| bare[at])
        })
        .or_else(|| {
            sub_words
                .iter()
                .map(String::as_str)
                .find(|word| ALWAYS_WAITS.contains(word))
        })
        .or_else(|| {
            ALWAYS_WAITS_PHRASES
                .iter()
                .copied()
                .find(|phrase| joined.contains(&format!(" {phrase} ")))
        })
        .map(|found| format!("\"{found}\""))
}

/// Whether `token` is a command-line flag: `-x` or `--flag`.
fn flag(token: &str) -> bool {
    let rest = token.strip_prefix("--").or_else(|| token.strip_prefix('-'));
    rest.is_some_and(|rest| rest.starts_with(|ch: char| ch.is_ascii_alphabetic()))
}

/// Whether `token` is an absolute path such as `/usr/bin/x`; "10/20" is not.
fn absolute_path(token: &str) -> bool {
    token
        .strip_prefix('/')
        .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_alphanumeric()))
}

/// Whether `token` names a file with one of `extensions`.
fn has_extension(token: &str, extensions: &[&str]) -> bool {
    extensions
        .iter()
        .any(|extension| token.len() > extension.len() && token.ends_with(extension))
}

/// Whether `words[at]` names access to hand over; "the key points" is prose.
fn access_word(words: &[&str], at: usize) -> bool {
    match words[at] {
        "access" | "permission" | "permissions" => true,
        "key" | "keys" => words
            .get(at + 1)
            .is_none_or(|next| ["", "to", "with", "for", "from", "and", "or"].contains(next)),
        _ => false,
    }
}

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
