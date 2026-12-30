//! Merging a bundle's files, settings and secrets into what this server has: what it has stays,
//! the bundle fills in what it lacks.

use std::{
    io::{self, BufRead, Write as _},
    path::{Path, PathBuf},
};

use rushdino_common::{AppError, Result};

use super::{
    classify,
    export::{parse_table, portable_config},
};

/// An append-only list of the paths a step moves from one folder to another, each written
/// before its move: a failure (or a stop half-way) moves back what it lists, and the backup
/// knows what the step moved.
pub(super) struct MoveLog {
    file: std::fs::File,
    from: PathBuf,
    to: PathBuf,
}

impl MoveLog {
    pub(super) fn create(log: &Path, from: &Path, to: &Path) -> io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)?;
        Ok(Self {
            file,
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        })
    }

    /// Moves `from/rel` to `to/rel`, after logging it.
    pub(super) fn move_rel(&mut self, rel: &str) -> io::Result<()> {
        let line = serde_json::to_string(rel).map_err(io::Error::other)?;
        writeln!(self.file, "{line}")?;
        self.file.flush()?;
        let to = self.to.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        super::import::move_path(&self.from.join(rel), &to)
    }
}

/// The paths `log` lists, in the order they moved; none when there is no log.
pub(super) fn logged(log: &Path) -> io::Result<Vec<String>> {
    let file = match std::fs::File::open(log) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for line in io::BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        // A line cut short by a stop half-way names no move that happened.
        if let Ok(path) = serde_json::from_str::<String>(&line) {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Files the bundle added and files both had (this server's copy stays).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct FilesMerge {
    pub added: u64,
    pub kept: u64,
}

/// Moves into `home`'s carried folders what the bundle's (`staged`) have and `home` lacks, one
/// file or whole folder at a time, through `log` (from `staged` to `home`).
pub(super) fn merge_files(staged: &Path, home: &Path, log: &mut MoveLog) -> io::Result<FilesMerge> {
    let mut merged = FilesMerge::default();
    for dir in classify::CARRIED_DIRS {
        let from = staged.join(dir);
        if from.is_dir() {
            merge_tree(&from, &home.join(dir), dir, log, &mut merged)?;
        }
    }
    Ok(merged)
}

fn merge_tree(
    from: &Path,
    to: &Path,
    rel: &str,
    log: &mut MoveLog,
    merged: &mut FilesMerge,
) -> io::Result<()> {
    match std::fs::symlink_metadata(to) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let files = count_files(from)?;
            log.move_rel(rel)?;
            merged.added += files;
        }
        Err(error) => return Err(error),
        // A package is one versioned unit. Never mix in files from another version.
        Ok(_) if rel.starts_with("plugins/") => merged.kept += count_files(from)?,
        Ok(meta) if meta.is_dir() && from.is_dir() => {
            let mut entries: Vec<_> = std::fs::read_dir(from)?.collect::<io::Result<_>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                // A bundle only carries names that are text.
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                merge_tree(
                    &entry.path(),
                    &to.join(&name),
                    &format!("{rel}/{name}"),
                    log,
                    merged,
                )?;
            }
        }
        Ok(_) => merged.kept += count_files(from)?,
    }
    Ok(())
}

fn count_files(path: &Path) -> io::Result<u64> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Ok(1);
    }
    let mut count = 0;
    for entry in std::fs::read_dir(path)? {
        count += count_files(&entry?.path())?;
    }
    Ok(count)
}

/// Settings lists whose entries are told apart by a key: the bundle's entries this server lacks
/// are added; any other list stays this server's.
const KEYED_LISTS: &[(&str, &str)] = &[("profiles", "id"), ("mcp_servers", "name")];

/// This server's `config.toml` (`live`) with what the bundle's portable settings have and it
/// lacks: provider profiles and MCP servers it does not have, and any setting it does not name
/// that differs from the default (a server that saves its settings writes the defaults out, and
/// those change nothing here). Returns the merged settings and the names of what was filled in.
pub(super) fn merge_config(live: &str, incoming: &str) -> Result<(String, Vec<String>)> {
    let mut merged = parse_table(live)?;
    let incoming = portable_config(parse_table(incoming)?);
    let defaults = toml::Table::try_from(rushdino_common::AppConfig::default()).ok();
    let mut filled = Vec::new();
    for (key, value) in incoming {
        match KEYED_LISTS.iter().find(|(list, _)| *list == key) {
            Some((_, id)) => merge_list(&mut merged, key, value, id, &mut filled),
            None => fill(&mut merged, key, value, defaults.as_ref(), "", &mut filled),
        }
    }
    let text = toml::to_string(&merged)
        .map_err(|error| AppError::Validation(format!("cannot write the settings: {error}")))?;
    Ok((text, filled))
}

/// Puts `value` at `key` in `target` where `target` lacks it, leaf by leaf, skipping a leaf
/// that equals its default in `defaults`.
fn fill(
    target: &mut toml::Table,
    key: String,
    value: toml::Value,
    defaults: Option<&toml::Table>,
    prefix: &str,
    filled: &mut Vec<String>,
) {
    let path = if prefix.is_empty() {
        key.clone()
    } else {
        format!("{prefix}.{key}")
    };
    let default = defaults.and_then(|defaults| defaults.get(&key));
    match (target.get_mut(&key), value) {
        (Some(toml::Value::Table(existing)), toml::Value::Table(incoming)) => {
            let defaults = default.and_then(toml::Value::as_table);
            for (key, value) in incoming {
                fill(existing, key, value, defaults, &path, filled);
            }
        }
        (Some(_), _) => {}
        (None, toml::Value::Table(incoming)) => {
            let defaults = default.and_then(toml::Value::as_table);
            let mut table = toml::Table::new();
            for (key, value) in incoming {
                fill(&mut table, key, value, defaults, &path, filled);
            }
            if !table.is_empty() {
                target.insert(key, toml::Value::Table(table));
            }
        }
        (None, value) => {
            if default != Some(&value) {
                target.insert(key, value);
                filled.push(path);
            }
        }
    }
}

fn merge_list(
    target: &mut toml::Table,
    key: String,
    value: toml::Value,
    id: &str,
    filled: &mut Vec<String>,
) {
    let toml::Value::Array(incoming) = value else {
        return;
    };
    let entry_id = |entry: &toml::Value| {
        entry
            .get(id)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
    };
    let list = target
        .entry(key.clone())
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    let Some(list) = list.as_array_mut() else {
        return;
    };
    for entry in incoming {
        let Some(name) = entry_id(&entry) else {
            continue;
        };
        if !list
            .iter()
            .any(|existing| entry_id(existing).as_deref() == Some(name.as_str()))
        {
            list.push(entry);
            filled.push(format!("{key} \"{name}\""));
        }
    }
}

fn is_empty(value: &toml::Value) -> bool {
    match value {
        toml::Value::String(text) => text.trim().is_empty(),
        toml::Value::Table(table) => table.is_empty(),
        toml::Value::Array(list) => list.is_empty(),
        _ => false,
    }
}

/// This server's `credentials.toml` (`live`) with the bundle's secrets it lacks. Each entry (a
/// profile's sign-in, a bot's token, a connector's grant) is taken or left whole: mixing the
/// tokens of two sign-ins would break both. Its own API secret is never touched. Returns the merged secrets and the names (never
/// the values) of what was filled in.
pub(super) fn merge_credentials(live: &str, incoming: &str) -> Result<(String, Vec<String>)> {
    let parse = |text: &str| {
        text.parse::<toml::Table>()
            .map_err(|error| AppError::Validation(format!("cannot read the secrets: {error}")))
    };
    let mut merged = parse(live)?;
    let mut filled = Vec::new();
    for (key, value) in parse(incoming)? {
        if key == "api_secret" || is_empty(&value) {
            continue;
        }
        match (merged.get_mut(&key), value) {
            (Some(toml::Value::Table(existing)), toml::Value::Table(entries)) => {
                for (name, entry) in entries {
                    let lacking = existing.get(&name).is_none_or(is_empty);
                    if lacking && !is_empty(&entry) {
                        filled.push(format!("{key}.{name}"));
                        existing.insert(name, entry);
                    }
                }
            }
            (Some(existing), value) if is_empty(existing) => {
                filled.extend(names(&key, &value));
                *existing = value;
            }
            (None, value) => {
                filled.extend(names(&key, &value));
                merged.insert(key, value);
            }
            _ => {}
        }
    }
    let text = toml::to_string(&merged)
        .map_err(|error| AppError::Validation(format!("cannot write the secrets: {error}")))?;
    Ok((text, filled))
}

/// The names a filled-in secret goes by: a table's entries, or the key.
fn names(key: &str, value: &toml::Value) -> Vec<String> {
    match value {
        toml::Value::Table(entries) => entries.keys().map(|name| format!("{key}.{name}")).collect(),
        _ => vec![key.to_owned()],
    }
}

#[cfg(test)]
#[path = "merge_home_tests.rs"]
mod tests;
