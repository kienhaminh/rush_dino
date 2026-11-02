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
    "npx",
    "kubectl",
    "python3",
    "grant",
    "revoke",
    "permit",
    "authorize",
    "authorise",
    "password",
    "passwords",
    "passphrase",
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
    "access key",
    "force push",
    "force pushing",
    "force pushed",
    "write access",
    "push access",
    "root access",
];

/// Programs that wait when written in lowercase before an argument: `make clean`, `go vet`.
const PROGRAMS: &[&str] = &[
    "cargo",
    "rustfmt",
    "rustup",
    "docker",
    "terraform",
    "gradle",
    "mvn",
    "xcodebuild",
    "psql",
    "sqlite3",
    "pnpm",
    "npm",
    "pip",
    "pip3",
    "brew",
    "python",
    "yarn",
    "bun",
    "deno",
    "go",
    "make",
    "node",
    "swift",
    "git",
    "java",
    "ruby",
];

/// Verbs that wait before any object, unless a determiner makes them nouns: "a CI run".
const EXECUTION_VERBS: &[&str] = &[
    "run",
    "execute",
    "invoke",
    "launch",
    "install",
    "uninstall",
    "reinstall",
    "deploy",
    "push",
];

/// Words before an execution verb that make it a noun.
const DETERMINERS: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "your", "our", "their", "my", "its",
    "each", "every", "any", "all", "some", "ci",
];

/// Words after a program name that are not its argument: "go with", "make the".
const FUNCTION_WORDS: &[&str] = &[
    "to", "with", "on", "in", "at", "from", "of", "for", "and", "or", "but", "over", "under",
    "than", "as", "by", "into", "through", "past", "before", "after", "when", "if", "is", "are",
    "was", "were", "be", "not", "no", "vs", "versus", "it", "them",
];

/// Verbs that hand over access when an access word follows within three words.
const SHARING_VERBS: &[&str] = &["give", "share", "send", "hand"];

/// Scripts that wait wherever they appear.
const SCRIPT_EXTENSIONS: &[&str] = &[".sh", ".bash", ".zsh", ".ps1", ".bat"];

/// Guidance targets one Project may hold: a skill, tool or shared Agent used there, or the
/// Project itself.
fn project_target(target: &str) -> bool {
    target == "project"
        || ["skill:", "tool:", "agent:"]
            .iter()
            .any(|prefix| target.starts_with(prefix))
}

/// Whether the current prompt delivery paths can carry this target in its scope.
pub(crate) fn guidance_target_supported(target: Option<&str>, claim_scope: &str) -> bool {
    let project = claim_scope.starts_with("project:");
    (target == Some("main") && !project) || (target == Some("project") && project)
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
/// one Project apply, but all Guidance waits because commands cannot be identified reliably.
/// Global Memory the user did not state in Main also waits.
pub(crate) fn waits_for_approval(reach: &Reach<'_>) -> Option<String> {
    let in_project = reach.claim_scope.starts_with("project:");
    if reach.kind == "guidance" {
        if let Some(found) = always_waits(reach.text) {
            return Some(format!("Guidance with {found} waits for approval"));
        }
        let target = reach.target.unwrap_or_default();
        if in_project && project_target(target) {
            return Some("Guidance waits for approval because it may contain a command".to_owned());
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

/// The URL, command, secret or permission in `text` that makes Guidance wait, if any. It errs
/// toward waiting: a false positive costs one approval, a false negative runs a command.
fn always_waits(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.contains("://") || lower.contains("www.") {
        return Some("a URL".to_owned());
    }
    if text.contains(['`', '|', '>', '<']) || text.contains("$ ") || text.contains("&&") {
        return Some("a command".to_owned());
    }
    // Whole tokens keep their inner punctuation: `--release`, `./deploy.sh`, `go-to-market`.
    let spaced: Vec<&str> = text.split_whitespace().collect();
    let ends_clause: Vec<bool> = spaced
        .iter()
        .map(|token| token.ends_with(['.', ',', ';', ':', '!', '?']))
        .collect();
    let raw: Vec<&str> = spaced
        .iter()
        .map(|token| {
            token
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')'])
                .trim_start_matches('(')
                .trim_matches(['"', '\'', '“', '”', '‘', '’'])
        })
        .collect();
    let tokens: Vec<String> = raw.iter().map(|token| token.to_lowercase()).collect();
    let bare: Vec<&str> = tokens
        .iter()
        .map(|token| token.trim_matches(|ch: char| !ch.is_alphanumeric()))
        .collect();
    let joins = |at: usize| at + 1 < tokens.len() && !ends_clause[at];
    let lowercase = |at: usize| {
        let sentence_start = at == 0 || spaced[at - 1].ends_with(['.', '!', '?']);
        sentence_start || !raw[at].starts_with(|ch: char| ch.is_uppercase())
    };
    let argument = |at: usize| {
        flag(&tokens[at])
            || file(&tokens[at])
            || raw[at].starts_with(|ch: char| ch.is_lowercase())
                && !DETERMINERS.contains(&bare[at])
                && !FUNCTION_WORDS.contains(&bare[at])
    };
    let mut found = (0..tokens.len()).find_map(|at| {
        let (token, word) = (tokens[at].as_str(), bare[at]);
        if EXECUTION_VERBS.contains(&word)
            && joins(at)
            && !(at > 0 && !ends_clause[at - 1] && DETERMINERS.contains(&bare[at - 1]))
        {
            let object = (at + 1..tokens.len())
                .take_while(|&next| next == at + 1 || !ends_clause[next - 1])
                .find(|&next| !DETERMINERS.contains(&bare[next]))
                .unwrap_or(at + 1);
            return Some(format!("{word} {}", tokens[object]));
        }
        // `npm/yarn` reads as `npm yarn`; a path such as `./bin/x` does not.
        let (name, rest) = token
            .split_once('/')
            .filter(|_| !token.starts_with(['.', '/', '~']))
            .unwrap_or((token, ""));
        if (PROGRAMS.contains(&name) || ALWAYS_WAITS.contains(&name)) && lowercase(at) {
            if !rest.is_empty() {
                return Some(format!("{name} {rest}"));
            }
            if joins(at) && argument(at + 1) {
                return Some(format!("{name} {}", tokens[at + 1]));
            }
        }
        if flag(token)
            || ["./", "../", "~/"]
                .iter()
                .any(|prefix| token.starts_with(prefix))
            || SCRIPT_EXTENSIONS
                .iter()
                .any(|extension| token.len() > extension.len() && token.ends_with(extension))
            || env_name(raw[at])
            || file(token)
                && at > 0
                && !ends_clause[at - 1]
                && !FUNCTION_WORDS.contains(&bare[at - 1])
            || matches!(word, "key" | "keys") && access_word(&bare, at)
        {
            return Some(raw[at].to_owned());
        }
        if !SHARING_VERBS.contains(&word) {
            return None;
        }
        (at + 1..tokens.len().min(at + 4))
            .take_while(|&next| !ends_clause[next - 1])
            .find(|&next| access_word(&bare, next))
            .map(|next| bare[next].to_owned())
    });
    if found.is_none() {
        // Sub-words split on every non-alphanumeric character: `GITHUB_TOKEN`, `sign-in`.
        let sub_words: Vec<String> = words(text)
            .into_iter()
            .map(|word| word.strip_suffix("'s").map(str::to_owned).unwrap_or(word))
            .collect();
        let joined = format!(" {} ", sub_words.join(" "));
        found = sub_words
            .iter()
            .find(|word| ALWAYS_WAITS.contains(&word.as_str()))
            .cloned()
            .or_else(|| {
                ALWAYS_WAITS_PHRASES
                    .iter()
                    .find(|phrase| joined.contains(&format!(" {phrase} ")))
                    .map(|phrase| (*phrase).to_owned())
            });
    }
    found.map(|found| format!("\"{found}\""))
}

/// Whether `token` is a command-line flag: `-x` or `--flag`.
fn flag(token: &str) -> bool {
    let rest = token.strip_prefix("--").or_else(|| token.strip_prefix('-'));
    rest.is_some_and(|rest| rest.starts_with(|ch: char| ch.is_ascii_alphabetic()))
}

/// Whether `token` is an absolute path (`/usr/bin/x`) or a file name (`manage.py`).
fn file(token: &str) -> bool {
    if token
        .strip_prefix('/')
        .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_alphanumeric()))
    {
        return true;
    }
    token.rsplit_once('.').is_some_and(|(name, extension)| {
        name.len() >= 2
            && (1..=4).contains(&extension.len())
            && extension
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
            && name.chars().any(|ch| ch.is_alphanumeric())
    })
}

/// Whether `token` is shaped like an environment variable: `GITHUB_TOKEN` or `$HOME`.
fn env_name(token: &str) -> bool {
    token
        .strip_prefix('$')
        .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_ascii_alphabetic()))
        || token.contains('_')
            && token.len() >= 3
            && token.chars().any(|ch| ch.is_ascii_uppercase())
            && token
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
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
