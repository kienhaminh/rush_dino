//! Markdown patches use a map owned by the local version chain. Only a patch that preserves
//! every boundary can carry the map forward. A restore, external save or new outline starts
//! another map, even if the same headings appear again.
use super::{KeptVersion, Path, SavedBy, digest, fs, index, keep, page_folder};
use crate::client::{ApiClient, local_disk};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use rushdino_local_client::tools::edit::{EditSpec, apply_edits};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ops::Range,
    sync::{Arc, LazyLock, Mutex, Weak},
};

#[derive(Clone, Deserialize, Default)]
#[serde(default)]
pub(in crate::client) struct Target {
    pub(in crate::client) file_id: String,
    region_id: String,
    region_hash: String,
    base_revision: String,
    task_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(in crate::client) struct Record {
    map: String,
    #[serde(default)]
    job_id: String,
    task_id: Option<String>,
    region_id: String,
    previous: String,
    // Index into the old map. Diff text is in its two content-addressed versions.
    section: usize,
}

fn map(version: &KeptVersion) -> &str {
    version
        .patch
        .as_ref()
        .map_or(&version.version.id, |p| &p.map)
}

struct Section<'a> {
    heading: &'a str,
    depth: u8,
    first: usize,
    last: usize,
    span: Range<usize>,
}

fn outline(text: &str) -> Result<Vec<Section<'_>>, String> {
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    let Ok(Node::Root(root)) = to_mdast(text, &options) else {
        return Err("Unable to identify Markdown sections".into());
    };
    let mut parts = Vec::new();
    let total = text.lines().count();
    for node in root.children {
        let Node::Heading(heading) = node else {
            continue;
        };
        let pos = heading.position.ok_or("Missing heading position")?;
        let start = pos.start.offset;
        let title = text
            .get(start..pos.end.offset)
            .ok_or("Invalid heading boundaries")?;
        if parts.is_empty() && start > 0 {
            parts.push(Section {
                heading: "",
                depth: 0,
                first: 1,
                last: total,
                span: 0..text.len(),
            });
        }
        if let Some(prev) = parts.last_mut() {
            prev.last = pos.start.line.saturating_sub(1);
            prev.span.end = start;
        }
        parts.push(Section {
            heading: title,
            depth: heading.depth,
            first: pos.start.line,
            last: total,
            span: start..text.len(),
        });
    }
    if parts.is_empty() {
        parts.push(Section {
            heading: "",
            depth: 0,
            first: 1,
            last: total,
            span: 0..text.len(),
        });
    }
    Ok(parts)
}

fn anchor(map: &str, i: usize) -> String {
    digest(&[map.as_bytes(), &(i as u64).to_be_bytes()])
}

pub(in crate::client) fn describe(
    root: &Path,
    path: &str,
    text: &str,
    revision: &str,
    from: usize,
    to: usize,
) -> Result<Value, String> {
    keep(
        root,
        path,
        text.as_bytes(),
        SavedBy::Elsewhere,
        revision.to_owned(),
        None,
    )?;
    let history = index(&page_folder(root, path));
    let last = history
        .versions
        .last()
        .ok_or("Markdown history unavailable")?;
    let fields = outline(text)?
        .into_iter()
        .enumerate()
        .filter(|(_, s)| s.first <= to && s.last >= from)
        .take(64)
        .map(|(i, s)| {
            json!({
                "region_id":anchor(map(last),i),
                "region_hash": digest(&[text[s.span].as_bytes()]),
                "start_line":s.first,"end_line":s.last,
                "heading":s.heading.chars().take(40).collect::<String>(),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!(fields))
}

pub(in crate::client) enum Outcome {
    AlreadyApplied,
    Save(String, Record),
    Conflict(Value),
}

const STALE: &str = "Conflict: the Markdown map changed or expired. Read this file again.";

fn related(parts: &[Section<'_>], a: usize, b: usize) -> bool {
    let (first, last) = (a.min(b), a.max(b));
    first == last
        || (parts[first].depth > 0
            && parts[first + 1..=last]
                .iter()
                .all(|p| p.depth > parts[first].depth))
}

impl Target {
    /// Verify the actual stored bytes under the disk gate, including on lease retry.
    pub(in crate::client) fn receipt(
        &self,
        root: &Path,
        path: &str,
        job_id: &str,
        entry: &Value,
    ) -> Result<Value, String> {
        let (bytes, revision) = local_disk::whole(root, path)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| STALE)?;
        let history = index(&page_folder(root, path));
        let last = history.versions.last().ok_or(STALE)?;
        if entry["id"] != self.file_id
            || entry["modifiedAt"] != revision
            || last.version.saved_at != revision
            || last.text != digest(&[&bytes])
        {
            return Err(STALE.into());
        }
        let parts = outline(text)?;
        let (i, previous_revision) =
            if let Some(record) = last.patch.as_ref().filter(|record| record.job_id == job_id) {
                let previous = history.versions.iter().rev().nth(1).ok_or(STALE)?;
                if previous.version.id != record.previous || record.region_id != self.region_id {
                    return Err(STALE.into());
                }
                (record.section, previous.version.saved_at.as_str())
            } else {
                // A different operation had already produced exactly this section.
                let i = (0..parts.len())
                    .find(|&i| anchor(map(last), i) == self.region_id)
                    .ok_or(STALE)?;
                (i, revision.as_str())
            };
        let id = anchor(map(last), i);
        let section = parts.get(i).ok_or(STALE)?;
        Ok(json!({"previous_id":self.region_id,"region_id":id,
            "region_hash":digest(&[text[section.span.clone()].as_bytes()]),
            "map_changed":id!=self.region_id,"previous_revision":previous_revision}))
    }

    pub(in crate::client) fn apply(
        &self,
        root: &Path,
        path: &str,
        text: &str,
        revision: &str,
        edits: &[EditSpec],
        job_id: &str,
    ) -> Result<Outcome, String> {
        let dir = page_folder(root, path);
        let history = index(&dir);
        let last = history.versions.last().ok_or(STALE)?;
        if last.text != digest(&[text.as_bytes()]) || last.version.saved_at != revision {
            return Err(STALE.into());
        }
        let pos = history
            .versions
            .iter()
            .rposition(|v| v.version.saved_at == self.base_revision)
            .ok_or(STALE)?;
        let base = &history.versions[pos];
        if map(base) != map(last) {
            return Err(STALE.into());
        }
        let before = fs::read_to_string(dir.join(&base.text)).map_err(|_| STALE)?;
        if digest(&[before.as_bytes()]) != base.text || local_disk::contains_secret(&before) {
            return Err(STALE.into());
        }
        let original = outline(&before)?;
        let i = (0..original.len())
            .find(|&i| anchor(map(base), i) == self.region_id)
            .ok_or(STALE)?;
        let old = &before[original[i].span.clone()];
        if digest(&[old.as_bytes()]) != self.region_hash || edits.is_empty() {
            return Err(STALE.into());
        }
        let most = local_disk::most_bytes(path) as usize;
        let (proposed, _) = apply_edits(old, edits, most)?;
        let current = outline(text)?;
        let section = current.get(i).ok_or(STALE)?;
        let latest = &text[section.span.clone()];
        if proposed == latest {
            return Ok(Outcome::AlreadyApplied);
        }
        let intervening = history.versions[pos + 1..].iter().rev().find(|v| {
            v.patch
                .as_ref()
                .is_none_or(|p| p.section >= current.len() || related(&current, p.section, i))
        });
        if old != latest || intervening.is_some() {
            let excerpt = |s: &str| s.chars().take(900).collect::<String>();
            return Ok(Outcome::Conflict(json!({
                "base":excerpt(old),"latest":excerpt(latest),"proposed":excerpt(&proposed),
                "author":intervening.unwrap_or(last).version.by,
                "revision":revision,"region_id":self.region_id,
                "truncated":([old,latest,&proposed].iter().any(|s|s.chars().count()>900)),
            })));
        }
        let mut after = text.to_owned();
        after.replace_range(section.span.clone(), &proposed);
        if after.len() > most {
            return Err("The text is too long".into());
        }
        let next = outline(&after)?;
        // In particular, reject an unclosed code fence which would swallow the next heading.
        if next.len() != current.len()
            || next.iter().zip(&current).enumerate().any(|(j, (a, b))| {
                a.depth != b.depth || (j != i && after[a.span.clone()] != text[b.span.clone()])
            })
        {
            return Err(
                "Conflict: this patch changes section boundaries. Keep the outline intact.".into(),
            );
        }
        let namespace = if next[i].heading == section.heading {
            map(last).to_owned()
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        Ok(Outcome::Save(
            after,
            Record {
                map: namespace,
                job_id: job_id.into(),
                task_id: self.task_id.clone(),
                region_id: self.region_id.clone(),
                previous: last.version.id.clone(),
                section: i,
            },
        ))
    }
}

// Each open editor owns its marker. Closing one window cannot clear another window's draft.
struct Draft {
    scope: String,
    path: String,
    alive: Weak<()>,
}
static DRAFTS: LazyLock<Mutex<Vec<Draft>>> = LazyLock::new(Mutex::default);

impl ApiClient {
    pub(crate) fn mark_markdown_draft(&self, space: &str, path: &str) -> Arc<()> {
        let marker = Arc::new(());
        let mut drafts = DRAFTS.lock().unwrap_or_else(|e| e.into_inner());
        drafts.retain(|d| d.alive.strong_count() > 0);
        drafts.push(Draft {
            scope: self.local_scope(space),
            path: path.into(),
            alive: Arc::downgrade(&marker),
        });
        marker
    }

    pub(in crate::client) fn has_markdown_draft(&self, space: &str, path: &str) -> bool {
        let scope = self.local_scope(space);
        DRAFTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|d| d.scope == scope && d.path == path && d.alive.strong_count() > 0)
    }
}
