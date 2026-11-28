use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};

use chrono::Utc;
use rushdino_common::text::truncate_chars;
use rushdino_common::{AppError, Result};

/// Manages per-agent task logs stored as Markdown files on disk.
///
/// Log files live at `{memory_root}/memory/agents/{agent_name}/tasks.md`.
/// Each entry records the task input and the agent's response, formatted in
/// Markdown so they can be read back as plain context by future invocations.
pub struct AgentTaskMemory {
    memory_root: PathBuf,
}

impl AgentTaskMemory {
    pub fn new(memory_root: PathBuf) -> Self {
        Self { memory_root }
    }

    /// Rejects agent names that could escape the memory directory.
    fn validate_name(name: &str) -> Result<()> {
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.starts_with('.')
        {
            return Err(AppError::Validation(format!(
                "invalid agent name for task memory: {name:?}"
            )));
        }
        Ok(())
    }

    /// Returns the path to the task log file for a given agent name.
    ///
    /// Path: `{memory_root}/memory/agents/{agent_name}/tasks.md`
    pub fn task_log_path(&self, agent_name: &str) -> PathBuf {
        self.memory_root
            .join("memory")
            .join("agents")
            .join(agent_name)
            .join("tasks.md")
    }

    /// Appends one task entry to the agent's task log.
    ///
    /// Creates parent directories if they do not exist. Truncates task and
    /// outcome to 200 chars each to keep the log manageable. Best-effort:
    /// callers should log warnings on failure rather than propagating errors.
    pub fn append_task(&self, agent_name: &str, task: &str, outcome: &str) -> Result<()> {
        Self::validate_name(agent_name)?;

        let path = self.task_log_path(agent_name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let timestamp = Utc::now().to_rfc3339();
        let task_preview = truncate_chars(task, 200);
        let outcome_preview = truncate_chars(outcome, 200);

        let entry = format!(
            "## {timestamp}\n\n**Task**: {task_preview}\n**Outcome**: {outcome_preview}\n\n---\n\n"
        );

        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        file.write_all(entry.as_bytes())?;

        Ok(())
    }

    /// Returns the path to a peer bot's seat-scoped memory file.
    ///
    /// Path: `{memory_root}/agents/{agent_name}/MEMORY.md`
    pub fn bot_memory_path(&self, agent_name: &str) -> PathBuf {
        self.memory_root
            .join("agents")
            .join(agent_name)
            .join("MEMORY.md")
    }

    /// Reads the peer bot's seat-scoped `MEMORY.md` content if present and non-empty.
    pub fn load_bot_memory(&self, agent_name: &str) -> Option<String> {
        Self::validate_name(agent_name).ok()?;
        let content = fs::read_to_string(self.bot_memory_path(agent_name)).ok()?;
        let trimmed = content.trim();
        (!trimmed.is_empty()).then(|| truncate_chars(trimmed, 4000).to_owned())
    }

    /// Writes the peer bot's seat-scoped `MEMORY.md` file.
    pub fn save_bot_memory(&self, agent_name: &str, content: &str) -> Result<()> {
        Self::validate_name(agent_name)?;
        let path = self.bot_memory_path(agent_name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, content)?;
        Ok(())
    }

    /// Returns the most recent lines of the agent's task log, capped cleanly at `max_chars`.
    pub fn load_recent_task_log(&self, agent_name: &str, max_chars: usize) -> Option<String> {
        let log = self.load_task_log(agent_name)?;
        let trimmed = log.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.chars().count() <= max_chars {
            return Some(trimmed.to_owned());
        }
        let mut kept: Vec<&str> = Vec::new();
        let mut used = 0usize;
        for line in trimmed.lines().rev() {
            let line_len = line.chars().count() + usize::from(!kept.is_empty());
            if used + line_len > max_chars && !kept.is_empty() {
                break;
            }
            used += line_len;
            kept.push(line);
        }
        kept.reverse();
        let out = kept.join("\n");
        Some(if out.chars().count() > max_chars {
            truncate_chars(&out, max_chars).to_owned()
        } else {
            out
        })
    }

    /// Returns the last 100 lines of the task log, or `None` if the file does not exist.
    pub fn load_task_log(&self, agent_name: &str) -> Option<String> {
        Self::validate_name(agent_name).ok()?;
        let path = self.task_log_path(agent_name);
        let content = fs::read_to_string(&path).ok()?;
        if content.is_empty() {
            return None;
        }

        // Return only the last 100 lines to avoid overwhelming context.
        let lines: Vec<&str> = content.lines().collect();
        let start = lines.len().saturating_sub(100);
        Some(lines[start..].join("\n"))
    }
}

#[cfg(test)]
#[path = "agent_task_memory_tests.rs"]
mod tests;
