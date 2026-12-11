//! The @ picker's rules: which `@query` the cursor stands in, and the files, folders and Spaces
//! it offers. Bots are never offered here: each bot has its own chat, and a file window's whole
//! team joins by itself.

use crate::models::spaces::{FileKind, FolderSpace, SpacesData, TreeEntry, file_name};

/// Files offered at once, most recently changed first.
const MAX_FILES: usize = 6;
const MAX_FOLDERS: usize = 3;
const MAX_SPACES: usize = 3;

/// The `@query` the cursor ends: its `@` byte offset and the text after it. A query ends at
/// whitespace, and `@` must start the text or follow whitespace.
pub fn mention_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let at = before.rfind('@')?;
    let query = &before[at + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    let starts_word = before[..at]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    starts_word.then_some((at, query))
}

/// One row the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionItem {
    File {
        space: FolderSpace,
        entry: TreeEntry,
    },
    /// A folder: picking it walks into it; the walk's last row tags it whole.
    Folder {
        space: FolderSpace,
        entry: TreeEntry,
    },
    Space(FolderSpace),
    /// The last row inside a folder: tag the folder itself.
    WholeFolder {
        space: FolderSpace,
        path: String,
    },
}

impl MentionItem {
    /// The inline token's id: what the message carries for it.
    pub fn token_id(&self) -> String {
        match self {
            Self::File { space, entry } | Self::Folder { space, entry } => {
                format!("{}\u{1f}{}", space.id, entry.path)
            }
            Self::WholeFolder { space, path } => format!("{}\u{1f}{path}", space.id),
            Self::Space(space) => format!("{}\u{1f}", space.id),
        }
    }

    /// What the token shows in the text.
    pub fn token_label(&self) -> String {
        match self {
            Self::File { entry, .. } => entry.name().to_owned(),
            Self::Folder { entry, .. } => format!("{}/", entry.name()),
            Self::WholeFolder { path, .. } => format!("{}/", file_name(path)),
            Self::Space(space) => space.name.clone(),
        }
    }

    /// Picking walks into the folder instead of tagging it.
    pub fn walks_in(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }

    pub fn kind(&self) -> FileKind {
        match self {
            Self::File { entry, .. } => entry.kind,
            _ => FileKind::Folder,
        }
    }
}

/// What the picker shows: its header and rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MentionList {
    /// Inside a folder: "Space / folder".
    pub folder: Option<(String, String)>,
    pub items: Vec<MentionItem>,
}

/// The rows for `query`. A query with a `/` walks into the folder before its last `/` (in any
/// read Space that has it) and filters that folder's entries by the rest.
pub fn mention_items(data: &SpacesData, query: &str) -> MentionList {
    let needle =
        |name: &str, q: &str| q.is_empty() || name.to_lowercase().contains(&q.to_lowercase());
    if let Some((folder, rest)) = query.rsplit_once('/') {
        let folder = folder.trim_matches('/');
        for space in &data.list {
            let Some(tree) = data.trees.get(&space.id).and_then(|t| t.ready()) else {
                continue;
            };
            let is_folder = folder.is_empty()
                || tree
                    .entries
                    .iter()
                    .any(|e| e.path == folder && e.is_folder());
            if !is_folder {
                continue;
            }
            let mut children: Vec<&TreeEntry> = tree
                .entries
                .iter()
                .filter(|e| e.parent() == folder && needle(e.name(), rest))
                .collect();
            children.sort_by(|a, b| {
                b.is_folder()
                    .cmp(&a.is_folder())
                    .then_with(|| a.name().to_lowercase().cmp(&b.name().to_lowercase()))
            });
            let mut items: Vec<MentionItem> = children
                .into_iter()
                .map(|e| {
                    if e.is_folder() {
                        MentionItem::Folder {
                            space: space.clone(),
                            entry: e.clone(),
                        }
                    } else {
                        MentionItem::File {
                            space: space.clone(),
                            entry: e.clone(),
                        }
                    }
                })
                .collect();
            if folder.is_empty() {
                items.push(MentionItem::Space(space.clone()));
            } else {
                items.push(MentionItem::WholeFolder {
                    space: space.clone(),
                    path: folder.to_owned(),
                });
            }
            return MentionList {
                folder: Some((space.name.clone(), folder.to_owned())),
                items,
            };
        }
        return MentionList::default();
    }
    let recent = data.recent_files();
    let files = recent
        .iter()
        .filter(|(_, e)| !e.is_folder() && needle(e.name(), query))
        .take(MAX_FILES)
        .map(|(space, entry)| MentionItem::File {
            space: space.clone(),
            entry: entry.clone(),
        });
    let folders = recent
        .iter()
        .filter(|(_, e)| e.is_folder() && needle(e.name(), query))
        .take(MAX_FOLDERS)
        .map(|(space, entry)| MentionItem::Folder {
            space: space.clone(),
            entry: entry.clone(),
        });
    let spaces = data
        .list
        .iter()
        .filter(|s| needle(&s.name, query))
        .take(MAX_SPACES)
        .map(|s| MentionItem::Space(s.clone()));
    MentionList {
        folder: None,
        items: files.chain(folders).chain(spaces).collect(),
    }
}

/// Where a picked row sits, for the picker's right column: its Space and folder.
pub fn item_place(item: &MentionItem) -> String {
    match item {
        MentionItem::File { space, entry } | MentionItem::Folder { space, entry } => {
            let parent = entry.parent();
            if parent.is_empty() {
                space.name.clone()
            } else {
                format!("{} / {parent}", space.name)
            }
        }
        MentionItem::WholeFolder { .. } => String::new(),
        MentionItem::Space(_) => String::new(),
    }
}

/// The query after walking into `item`'s folder: its path and a `/`.
pub fn walk_query(item: &MentionItem) -> Option<String> {
    match item {
        MentionItem::Folder { entry, .. } => Some(format!("{}/", entry.path)),
        _ => None,
    }
}

/// A tagged item as the message carries it: a link the bots resolve through the `space` tool
/// and the transcript shows as a chip.
pub fn token_reference(token_id: &str, label: &str) -> String {
    let (space_id, path) = token_id.split_once('\u{1f}').unwrap_or((token_id, ""));
    let href =
        crate::models::spaces::space_file_link(space_id, if path.is_empty() { "." } else { path });
    format!("[{}]({href})", label.trim_start_matches('@'))
}

#[cfg(test)]
#[path = "mention_tests.rs"]
mod tests;
