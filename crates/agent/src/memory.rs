use std::{fs, path::PathBuf};

use rushdino_common::Result;

use crate::memory_bootstrap::{resolve_within_boundary, BootstrapFile};

#[derive(Clone)]
pub struct MemoryManager {
    root: PathBuf,
}

impl MemoryManager {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &PathBuf {
        &self.root
    }

    pub fn read_named(&self, file_name: &str) -> Result<String> {
        let path = self.resolve_named_path(file_name);
        Ok(fs::read_to_string(path)?)
    }

    /// Delete a named soul file if it exists. Returns true if the file was deleted.
    pub fn delete_named(&self, file_name: &str) -> bool {
        let path = self.resolve_named_path(file_name);
        match fs::remove_file(&path) {
            Ok(()) => {
                tracing::info!(file = %path.display(), "deleted memory file");
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => {
                tracing::warn!(file = %path.display(), error = %e, "failed to delete memory file");
                false
            }
        }
    }

    fn canonical_memory_path(&self) -> PathBuf {
        self.root.join("MEMORY.md")
    }

    fn resolve_named_path(&self, file_name: &str) -> PathBuf {
        let normalized = file_name.replace('\\', "/");
        let trimmed = normalized.trim_start_matches('/');
        if trimmed.eq_ignore_ascii_case("MEMORY.md") {
            return self.canonical_memory_path();
        }
        // Use boundary-aware resolver; fall back to a safe join on error.
        resolve_within_boundary(&self.root, trimmed).unwrap_or_else(|_| self.root.join(trimmed))
    }

    /// Structured bootstrap files for context diagnostics: the identity files. Memory is not a
    /// file and is never read here.
    pub fn collect_startup_files(&self) -> Vec<BootstrapFile> {
        let mut files = Vec::new();

        for name in ["SOUL.md", "USER.md", "TOOLS.md", "IDENTITY.md"] {
            let path = self.resolve_named_path(name);
            let content = fs::read_to_string(&path).ok();
            files.push(BootstrapFile {
                name: name.to_owned(),
                path,
                content,
            });
        }

        files
    }
}

/// The lowercase words of a recall query that are long enough to match on, in query order.
pub(crate) fn query_terms(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| term.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}
