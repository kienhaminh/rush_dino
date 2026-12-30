//! Merge keeps every file already at the destination, even if its contents differ.
//! Match paths on the desktop without disclosing either server's other names to its peer.
use super::{
    bundle, classify,
    export::{self, Item, HOME_PREFIX},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ring::hmac;
use rushdino_common::{AppError, Result};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

// Less than 600 KiB of JSON even when every candidate matches. Unlisted files travel normally.
const MAX_PATHS: usize = 12_000;
const MIN_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergeHints {
    pub salt: String,
    pub matches: HashSet<String>,
}

fn path_key(salt: &str) -> Result<hmac::Key> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(salt)
        .ok()
        .filter(|v| v.len() == 32)
        .ok_or_else(|| AppError::Validation("Invalid file inventory salt".into()))?;
    Ok(hmac::Key::new(hmac::HMAC_SHA256, &bytes))
}

fn token(key: &hmac::Key, path: &str) -> String {
    URL_SAFE_NO_PAD.encode(hmac::sign(key, path.as_bytes()))
}

pub(crate) async fn inventory(home: PathBuf, salt: String) -> Result<Vec<String>> {
    let key = path_key(&salt)?;
    tokio::task::spawn_blocking(move || {
        let (mut files, _) = export::carried_files(&home, &[])?;
        files.retain(|file| file.source.is_some() && file.size >= MIN_BYTES);
        if files.len() > MAX_PATHS {
            files.select_nth_unstable_by_key(MAX_PATHS, |file| std::cmp::Reverse(file.size));
            files.truncate(MAX_PATHS);
        }
        Ok(files.iter().map(|file| token(&key, &file.path)).collect())
    })
    .await
    .map_err(|err| AppError::Agent(err.to_string()))?
}

impl MergeHints {
    pub(super) fn omit_existing(&self, files: &mut Vec<Item>) -> Result<Vec<String>> {
        let key = path_key(&self.salt)?;
        if self.matches.len() > MAX_PATHS {
            return Err(AppError::Validation("Too many merge hints".into()));
        }
        let mut kept = Vec::new();
        files.retain(|file| {
            if file.source.is_some()
                && file.size >= MIN_BYTES
                && self.matches.contains(&token(&key, &file.path))
            {
                kept.push(file.path.clone());
                false
            } else {
                true
            }
        });
        Ok(kept)
    }
}

/// A hint can save bytes, never authorize a missing file. Check at staging and again at apply.
pub(super) fn verify(home: &Path, kept: &[String], merging: bool) -> Result<()> {
    if kept.is_empty() {
        return Ok(());
    }
    if !merging || kept.len() > MAX_PATHS {
        return Err(AppError::Validation(
            "This bundle requires a matching merge destination".into(),
        ));
    }
    for path in kept {
        bundle::check_path(path)?;
        let mut parts = path.split('/');
        if parts.next() != Some(HOME_PREFIX)
            || !parts
                .clone()
                .next()
                .is_some_and(|root| classify::CARRIED_DIRS.contains(&root))
        {
            return Err(AppError::Validation("Invalid merge inventory".into()));
        }
        let mut current = home.to_path_buf();
        let mut parts = parts.peekable();
        while let Some(name) = parts.next() {
            current.push(name);
            if !std::fs::symlink_metadata(&current).is_ok_and(|m| {
                if parts.peek().is_some() {
                    m.is_dir()
                } else {
                    m.is_file()
                }
            }) {
                return Err(AppError::Conflict(
                    "Destination files changed during the merge. Retry the move.".into(),
                ));
            }
        }
    }
    Ok(())
}
