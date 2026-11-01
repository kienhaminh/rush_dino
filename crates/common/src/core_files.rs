//! Size limits for the hand-authored files Main's system prompt carries.

use crate::{AppError, Result};

/// Character limit for a core file in Main's prompt; `None` for files the prompt does not carry.
pub fn prompt_limit(name: &str) -> Option<usize> {
    match name {
        "AGENTS.md" | "BOOTSTRAP.md" => Some(8_000),
        "SOUL.md" | "USER.md" => Some(4_000),
        "IDENTITY.md" => Some(2_000),
        _ => None,
    }
}

/// Refuses a write that would put more than the file's limit into the prompt.
pub fn check_size(name: &str, content: &str) -> Result<()> {
    let Some(limit) = prompt_limit(name) else {
        return Ok(());
    };
    let length = content.chars().count();
    if length > limit {
        return Err(AppError::Validation(format!(
            "{name} has {length} characters; the limit is {limit}. Shorten it before saving."
        )));
    }
    Ok(())
}

/// The file as the prompt carries it: a file edited past its limit outside RushDino is cut and marked.
pub fn fit(name: &str, content: &str) -> String {
    let Some(limit) = prompt_limit(name) else {
        return content.to_owned();
    };
    match content.char_indices().nth(limit) {
        None => content.to_owned(),
        Some((end, _)) => format!(
            "{}\n\n[{name} is cut at {limit} characters; shorten the file.]",
            &content[..end]
        ),
    }
}

#[cfg(test)]
#[path = "core_files_tests.rs"]
mod tests;
