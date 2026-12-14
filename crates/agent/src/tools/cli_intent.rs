//! Shared by the agent and the desktop. Only a leading operator directive grants a
//! single operation. Never infer permission from a reference in prose or a transcript.
#[derive(Debug, PartialEq, Eq)]
pub enum CliIntent<'a> {
    Run(&'a str),
    Check,
}

pub fn cli_intent(text: &str) -> Option<CliIntent<'_>> {
    let text = text.trim();
    let lower = text.to_lowercase();
    if matches!(
        lower.as_str(),
        "check codex cli" | "check codex" | "kiểm tra codex cli" | "kiểm tra codex"
    ) {
        return Some(CliIntent::Check);
    }
    let directive = lower
        .strip_prefix("hãy ")
        .or_else(|| lower.strip_prefix("please "))
        .unwrap_or(&lower);
    let rest = if let Some(rest) = directive.strip_prefix("codex exec ") {
        rest
    } else {
        let rest = ["dùng ", "chạy ", "sử dụng ", "use ", "run "]
            .iter()
            .find_map(|verb| directive.strip_prefix(verb))?;
        let rest = rest
            .strip_prefix("codex cli")
            .or_else(|| rest.strip_prefix("codex"))?;
        // Require a task delimiter or a recognizable imperative. A sentence
        // about when to use Codex ("Dùng Codex chỉ khi ...") is not a grant.
        rest.strip_prefix(':').or_else(|| {
            let words = rest.strip_prefix(' ')?.trim_start();
            words
                .strip_prefix("để ")
                .or_else(|| words.strip_prefix("to "))
                .or_else(|| {
                    let verb = words.split_whitespace().next()?;
                    matches!(
                        verb,
                        "review"
                            | "audit"
                            | "check"
                            | "inspect"
                            | "analyze"
                            | "explain"
                            | "scan"
                            | "read"
                            | "debug"
                            | "đọc"
                            | "xem"
                            | "rà"
                            | "kiểm"
                            | "phân"
                            | "tìm"
                    )
                    .then_some(words)
                })
        })?
    };
    let rest = rest.trim_start();
    if rest.is_empty()
        || rest.starts_with(['-', '.', ',', ';', '!'])
        || rest.contains(['?', '\0'])
        || rest.chars().count() > 4000
    {
        return None;
    }
    // Unicode lowercasing can change byte lengths. Only the known prefix is sliced.
    let task = text.get(lower.len() - rest.len()..)?;
    (task.to_lowercase() == rest).then_some(CliIntent::Run(task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_direct_tasks_or_explicit_checks() {
        for text in [
            "Dùng Codex CLI để review",
            "Hãy chạy Codex: review",
            "Please use Codex to review",
            "codex exec review",
            "Dùng Codex review",
        ] {
            assert_eq!(cli_intent(text), Some(CliIntent::Run("review")));
        }
        assert_eq!(
            cli_intent("Run Codex CLI: Audit İ"),
            Some(CliIntent::Run("Audit İ"))
        );
        assert_eq!(cli_intent("Check Codex CLI"), Some(CliIntent::Check));
        for text in [
            "review",
            "Codex CLI",
            "Dùng Codex CLI",
            "Đừng dùng Codex để review",
            "Dùng Codex có được không?",
            "Dùng Codex khi tôi yêu cầu",
            "Dùng Codex chỉ khi tôi yêu cầu",
            "Dùng Codex CLI nghĩa là gì",
            "Use Codex CLI as a last resort",
            "Why use Codex CLI",
            "run codex if needed",
            "> run codex review",
            "transcript\ncodex exec review",
            "codex exec --help",
        ] {
            assert_eq!(cli_intent(text), None, "{text}");
        }
    }
}
