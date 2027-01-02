//! Pre-execution guard blocking catastrophic or unconfirmed irreversible shell commands that
//! Git Checkpoints cannot undo.
use rushdino_common::models::ToolCall;

use super::{GuardAction, ToolInterceptor};

/// Inspects `bash` tool calls and blocks catastrophic commands outright or irreversible commands
/// that lack explicit confirmation in the authenticated Operator's direct-chat message.
pub struct CommandGuard {
    operator_text: Option<String>,
    strict_background: bool,
}

impl CommandGuard {
    pub fn new(operator_text: Option<String>, strict_background: bool) -> Self {
        let normalized = if strict_background {
            None
        } else {
            operator_text
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| !s.trim().is_empty())
        };
        Self {
            operator_text: normalized,
            strict_background,
        }
    }

    fn evaluate_command(&self, raw_cmd: &str) -> GuardAction {
        let normalized = normalize_whitespace(raw_cmd);
        let lower = normalized.to_ascii_lowercase();

        // Tier 1 — Catastrophic commands: NEVER allowed, even with chat confirmation.
        if let Some(reason) = detect_catastrophic(&normalized, &lower) {
            return GuardAction::Block(format!(
                "blocked catastrophic shell command ({reason}); this operation is never permitted"
            ));
        }

        // Tier 2 — Irreversible commands: always blocked in background runs; in direct chat,
        // require explicit Operator intent in the current message.
        if let Some((kind, reason)) = detect_irreversible(&normalized, &lower) {
            if self.strict_background {
                return GuardAction::Block(format!(
                    "blocked irreversible command in background run ({reason}); report this to the user instead"
                ));
            }
            if !self.operator_confirmed(kind) {
                return GuardAction::Block(format!(
                    "blocked irreversible command ({reason}): ask the user to explicitly confirm before running it"
                ));
            }
        }

        GuardAction::Continue
    }

    fn operator_confirmed(&self, kind: IrreversibleKind) -> bool {
        let Some(text) = self.operator_text.as_deref() else {
            return false;
        };
        match kind {
            IrreversibleKind::GitForcePush => {
                text.contains("force push")
                    || text.contains("force-push")
                    || text.contains("push --force")
                    || text.contains("push -f")
                    || text.contains("--force-with-lease")
            }
            IrreversibleKind::GitResetHard => {
                text.contains("reset --hard") || text.contains("hard reset")
            }
            IrreversibleKind::GitClean => text.contains("git clean"),
            IrreversibleKind::RecursiveDelete => {
                text.contains("rm -rf")
                    || text.contains("rm -fr")
                    || text.contains("delete ")
                    || text.contains("xóa ")
                    || text.contains("xoa ")
            }
            IrreversibleKind::DatabaseDrop => {
                text.contains("drop table")
                    || text.contains("drop database")
                    || text.contains("truncate table")
            }
            IrreversibleKind::InfraDestroy => {
                text.contains("kubectl delete")
                    || text.contains("terraform destroy")
                    || text.contains("docker system prune")
            }
        }
    }
}

impl ToolInterceptor for CommandGuard {
    fn before(&self, call: &ToolCall) -> GuardAction {
        if call.name != "bash" {
            return GuardAction::Continue;
        }
        let Some(cmd) = call.arguments.get("command").and_then(|v| v.as_str()) else {
            return GuardAction::Continue;
        };
        self.evaluate_command(cmd)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IrreversibleKind {
    GitForcePush,
    GitResetHard,
    GitClean,
    RecursiveDelete,
    DatabaseDrop,
    InfraDestroy,
}

fn detect_catastrophic(cmd: &str, lower: &str) -> Option<&'static str> {
    if lower.contains("mkfs.") || has_command_token(lower, "mkfs") {
        return Some("filesystem format (mkfs)");
    }
    if has_command_token(lower, "dd") && lower.contains("of=/dev/") {
        return Some("raw block device write (dd of=/dev/...)");
    }
    if lower.contains("chmod -r 777 /") || lower.contains("chmod -rf 777 /") {
        return Some("recursive world-writable chmod on /");
    }
    for segment in split_shell_segments(cmd) {
        if let Some(targets) = extract_rm_rf_targets(segment) {
            for target in targets {
                let cleaned = target.trim_matches(['"', '\'']);
                if is_catastrophic_rm_target(cleaned) {
                    return Some("recursive delete targeting root, home, cwd, or wildcard");
                }
            }
        }
    }
    None
}

fn detect_irreversible(cmd: &str, lower: &str) -> Option<(IrreversibleKind, &'static str)> {
    for segment in split_shell_segments(cmd) {
        let seg_lower = segment.to_ascii_lowercase();
        let tokens: Vec<&str> = seg_lower.split_whitespace().collect();
        if tokens.first() == Some(&"git") {
            let sub = tokens.get(1).copied().unwrap_or("");
            if sub == "push"
                && tokens.iter().skip(2).any(|t| {
                    matches!(*t, "-f" | "--force" | "--force-with-lease")
                        || t.starts_with("--force-with-lease=")
                        || (t.starts_with('+') && t.len() > 1)
                })
            {
                return Some((IrreversibleKind::GitForcePush, "git push --force"));
            }
            if sub == "reset" && tokens.iter().skip(2).any(|t| *t == "--hard") {
                return Some((IrreversibleKind::GitResetHard, "git reset --hard"));
            }
            if sub == "clean"
                && tokens.iter().skip(2).any(|t| {
                    *t == "--force"
                        || (t.starts_with('-') && !t.starts_with("--") && t.contains('f'))
                })
            {
                return Some((IrreversibleKind::GitClean, "git clean -f"));
            }
        }

        if let Some(targets) = extract_rm_rf_targets(segment)
            && targets
                .iter()
                .any(|t| !is_safe_scratch_target(t.trim_matches(['"', '\''])))
        {
            return Some((
                IrreversibleKind::RecursiveDelete,
                "rm -rf outside scratch/temp directory",
            ));
        }
    }

    if lower.contains("drop database")
        || lower.contains("drop table")
        || lower.contains("truncate table")
    {
        return Some((
            IrreversibleKind::DatabaseDrop,
            "SQL DROP/TRUNCATE statement",
        ));
    }
    if lower.contains("kubectl delete") {
        return Some((IrreversibleKind::InfraDestroy, "kubectl delete"));
    }
    if lower.contains("terraform destroy") {
        return Some((IrreversibleKind::InfraDestroy, "terraform destroy"));
    }
    if lower.contains("docker system prune")
        && (lower.contains(" -a") || lower.contains("--all") || lower.contains("--volumes"))
    {
        return Some((IrreversibleKind::InfraDestroy, "docker system prune"));
    }

    None
}

fn split_shell_segments(cmd: &str) -> Vec<&str> {
    cmd.split([';', '|', '&', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

fn extract_rm_rf_targets(segment: &str) -> Option<Vec<&str>> {
    let mut tokens = segment.split_whitespace().peekable();
    while let Some(tok) = tokens.peek() {
        if *tok == "sudo" || *tok == "command" || tok.contains('=') {
            tokens.next();
        } else {
            break;
        }
    }
    if tokens.next()? != "rm" {
        return None;
    }

    let mut recursive = false;
    let mut force = false;
    let mut targets = Vec::new();
    let mut after_double_dash = false;

    for tok in tokens {
        if !after_double_dash && tok == "--" {
            after_double_dash = true;
            continue;
        }
        if !after_double_dash && tok.starts_with("--") {
            match tok {
                "--recursive" => recursive = true,
                "--force" => force = true,
                _ => {}
            }
            continue;
        }
        if !after_double_dash && tok.starts_with('-') && tok.len() > 1 {
            let flags = &tok[1..];
            if flags.contains('r') || flags.contains('R') {
                recursive = true;
            }
            if flags.contains('f') {
                force = true;
            }
            continue;
        }
        targets.push(tok);
    }

    if recursive && force && !targets.is_empty() {
        Some(targets)
    } else {
        None
    }
}

fn is_catastrophic_rm_target(target: &str) -> bool {
    let trimmed = target.trim_end_matches('/');
    matches!(
        target,
        "/" | "/*" | "~" | "~/" | "~/*" | "$HOME" | "${HOME}" | "." | "./" | ".." | "../" | "*"
    ) || matches!(trimmed, "" | "~" | "$HOME" | "${HOME}" | "." | "..")
}

fn is_safe_scratch_target(target: &str) -> bool {
    if target.contains("..") {
        return false;
    }
    target.starts_with("/tmp/")
        || target.starts_with("/private/tmp/")
        || target.starts_with("/var/tmp/")
        || target.starts_with("$TMPDIR/")
        || target.starts_with("${TMPDIR}/")
        || target.starts_with("~/.rushdino/work/")
}

fn has_command_token(lower: &str, name: &str) -> bool {
    split_shell_segments(lower)
        .into_iter()
        .any(|seg| seg.split_whitespace().next() == Some(name))
}

fn normalize_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}
