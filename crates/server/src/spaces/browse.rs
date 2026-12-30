//! Bounded agent views over the desktop's last catalog. Never construct the UI tree here.
use futures::TryStreamExt;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use super::{clean_path, hybrid::is_sensitive_path, kinds::NewFileKind, SpaceStore};

#[derive(Clone, Copy, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Canvas,
    Slides,
    SvgFrame,
    Song,
    Video,
    Doc,
    Folder,
    Text,
    Image,
    Pdf,
    Audio,
    Footage,
    Other,
}

impl Kind {
    pub(crate) fn creation(self) -> Result<NewFileKind> {
        Ok(match self {
            Self::File => NewFileKind::File,
            Self::Canvas => NewFileKind::Canvas,
            Self::Slides => NewFileKind::Slides,
            Self::SvgFrame => NewFileKind::SvgFrame,
            Self::Song => NewFileKind::Song,
            Self::Video => NewFileKind::Video,
            Self::Doc => NewFileKind::Doc,
            _ => {
                return Err(AppError::Validation(
                    "kind is not a create_file template".into(),
                ))
            }
        })
    }

    fn matches(self, path: &str, kind: &str) -> bool {
        match self {
            Self::File => kind != "folder",
            Self::Slides => kind == "canvas" && path.to_ascii_lowercase().ends_with(".slides"),
            Self::SvgFrame => false,
            Self::Canvas => kind == "canvas",
            Self::Song => kind == "song",
            Self::Video => kind == "video",
            Self::Doc => kind == "doc",
            Self::Folder => kind == "folder",
            Self::Text => kind == "text",
            Self::Image => kind == "image",
            Self::Pdf => kind == "pdf",
            Self::Audio => kind == "audio",
            Self::Footage => kind == "footage",
            Self::Other => kind == "other",
        }
    }
}

pub(crate) enum Browse<'a> {
    List,
    Search {
        query: Option<&'a str>,
        kind: Option<Kind>,
    },
}

// A query may end in the middle of a word. Fold both forms of Greek sigma
// identically regardless of the characters following the match.
fn search_key(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect()
}

impl SpaceStore {
    pub(crate) async fn browse(
        &self,
        id: &str,
        path: Option<&str>,
        mode: Browse<'_>,
        plugin: &str,
        cursor: Option<&str>,
        limit: Option<u64>,
    ) -> Result<Value> {
        let limit = limit.unwrap_or(20);
        if !(1..=50).contains(&limit) {
            return Err(AppError::Validation(
                "list and search take a limit of 1 to 50".into(),
            ));
        }
        let folder = match path {
            None | Some("") => String::new(),
            Some(path) => clean_path(path)?,
        };
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            if is_sensitive_path(&folder) {
                return Err(AppError::Validation("invalid Space folder".into()));
            }
            format!("{folder}/")
        };
        let recursive = matches!(mode, Browse::Search { .. });
        let (query, filter) = match mode {
            Browse::List => (String::new(), None),
            Browse::Search { query, kind } => {
                let query = query.unwrap_or_default().trim();
                if (query.is_empty() && kind.is_none())
                    || query.len() > 4096
                    || matches!(kind, Some(Kind::SvgFrame))
                {
                    return Err(AppError::Validation("search needs a path fragment or catalog kind. Canvas frames are not indexed separately.".into()));
                }
                (search_key(query), kind)
            }
        };
        let after = cursor.unwrap_or(&prefix);
        if let Some(cursor) = cursor {
            if clean_path(cursor)? != cursor
                || is_sensitive_path(cursor)
                || !cursor
                    .strip_prefix(&prefix)
                    .is_some_and(|tail| recursive || !tail.contains('/'))
            {
                return Err(AppError::Validation(
                    "invalid cursor for this folder".into(),
                ));
            }
        }
        let mut tx = self.pool().begin().await?;
        let catalog = sqlx::query_as::<_, (String, bool, bool)>(
            "SELECT last_seen, truncated, EXISTS(SELECT 1 FROM space_local_grants WHERE space_id=?) \
             FROM space_local_catalogs WHERE space_id=?",
        ).bind(id).bind(id).fetch_optional(&mut *tx).await?;
        let Some((last_seen, truncated, linked)) = catalog else {
            return Ok(
                json!({"items": [], "linked": false, "truncated": false, "next_cursor": null}),
            );
        };
        if !folder.is_empty() {
            let kind: Option<String> = sqlx::query_scalar(
                "SELECT kind FROM space_local_entries WHERE space_id=? AND active=1 AND path=?",
            )
            .bind(id)
            .bind(&folder)
            .fetch_optional(&mut *tx)
            .await?;
            match kind.as_deref() {
                Some("folder") => (),
                None if truncated => {
                    return Ok(
                        json!({"items": [], "linked": linked, "needs_relink": !linked, "last_seen": last_seen, "truncated": true, "next_cursor": null}),
                    )
                }
                None => {
                    return Err(AppError::NotFound(
                        "folder missing from the last Space catalog".into(),
                    ))
                }
                Some(_) => return Err(AppError::Validation("path must name a folder".into())),
            }
        }
        // Seek by indexed path. A slash after the folder sorts immediately before '0'.
        // Stream candidates so Unicode matching works beyond SQLite's ASCII-only lower().
        let mut rows = sqlx::query_as::<_, (String, String)>(
            "SELECT path, CASE kind WHEN 'code' THEN 'text' ELSE kind END \
             FROM space_local_entries WHERE space_id=? AND active=1 AND path > ? \
             AND (? OR path < ?) AND (? OR instr(substr(path, length(?) + 1), '/') = 0) ORDER BY path",
        ).bind(id).bind(after).bind(folder.is_empty()).bind(format!("{folder}0"))
         .bind(recursive).bind(&prefix).fetch(&mut *tx);
        let mut items: Vec<Value> = Vec::new();
        let mut next = Value::Null;
        let mut path_bytes = 0;
        while let Some((path, kind)) = rows.try_next().await? {
            if (plugin != "space"
                && super::access::file_plugin(&path) != Some(plugin)
                && !(plugin == "documents" && super::access::is_table(&path)))
                || filter.is_some_and(|k| !k.matches(&path, &kind))
                || (!query.is_empty() && !search_key(&path).contains(&query))
                || is_sensitive_path(&path)
            {
                continue;
            }
            path_bytes += path.len();
            if items.len() == limit as usize || (!items.is_empty() && path_bytes > 12 * 1024) {
                next = items[items.len() - 1]["path"].clone();
                break;
            }
            items.push(json!({"path": path, "kind": kind}));
        }
        Ok(
            json!({"items": items, "next_cursor": next, "truncated": truncated,
            "linked": linked, "needs_relink": !linked, "last_seen": last_seen}),
        )
    }
}
