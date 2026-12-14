//! The @ picker offers files, folders and Spaces. In a group, its members appear first.

use crate::models::spaces::{FileKind, FolderSpace, SpacesData, TreeEntry, file_name};

/// Files offered at once, most recently changed first.
const MAX_FILES: usize = 6;
const MAX_FOLDERS: usize = 3;
const ROOT: &str = "@local";

fn visible_path(path: &str) -> &str {
    path.strip_prefix("@local/").unwrap_or_default()
}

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
    Bot {
        id: String,
        slug: String,
        name: String,
    },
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
            Self::Bot { id, .. } => id.clone(),
            Self::File { space, entry } | Self::Folder { space, entry } => {
                format!("{}\u{1f}{}", space.id, entry.path)
            }
            Self::WholeFolder { space, path } => format!("{}\u{1f}{path}", space.id),
            Self::Space(space) => format!("{}\u{1f}{ROOT}", space.id),
        }
    }

    /// What the token shows in the text.
    pub fn token_label(&self) -> String {
        match self {
            Self::Bot { slug, .. } => slug.clone(),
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

/// A member mention is sent as a literal @slug so the inbox router can address it.
pub(super) fn with_members(
    mut list: MentionList,
    members: &[String],
    agents: &[crate::models::AgentSummary],
    query: &str,
) -> MentionList {
    if members.is_empty() || query.contains('/') {
        return list;
    }
    let query = query.to_lowercase();
    let bots = agents
        .iter()
        .filter(|bot| {
            members.contains(&bot.id)
                && !bot.slug.is_empty()
                && (bot.name.to_lowercase().contains(&query)
                    || bot.slug.to_lowercase().contains(&query))
        })
        .take(6)
        .map(|bot| MentionItem::Bot {
            id: bot.id.clone(),
            slug: bot.slug.clone(),
            name: bot.name.clone(),
        });
    list.items.splice(0..0, bots);
    list
}

/// Walk visible folders while keeping the mount prefix on references sent to the bots.
pub fn mention_items(data: &SpacesData, query: &str) -> MentionList {
    let needle =
        |name: &str, q: &str| q.is_empty() || name.to_lowercase().contains(&q.to_lowercase());
    if let Some((folder, rest)) = query.rsplit_once('/') {
        let folder = folder.trim_matches('/');
        let path = if folder.is_empty() {
            ROOT.to_owned()
        } else {
            crate::models::spaces::join_path(ROOT, folder)
        };
        for space in data.list.iter().filter(|s| s.is_personal()) {
            let Some(tree) = data.trees.get(&space.id).and_then(|t| t.ready()) else {
                continue;
            };
            let is_folder =
                folder.is_empty() || tree.entries.iter().any(|e| e.path == path && e.is_folder());
            if !is_folder {
                continue;
            }
            let mut children: Vec<&TreeEntry> = tree
                .entries
                .iter()
                .filter(|e| e.parent() == path && needle(e.name(), rest))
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
                    path,
                });
            }
            return MentionList {
                folder: Some((space.name.clone(), folder.to_owned())),
                items,
            };
        }
        return MentionList::default();
    }
    let mut recent = data.recent_files();
    recent.retain(|(s, e)| s.is_personal() && e.path.starts_with("@local/"));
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
        .filter(|s| s.is_personal() && needle(&s.name, query))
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
            let parent = visible_path(entry.parent());
            if parent.is_empty() {
                space.name.clone()
            } else {
                format!("{} / {parent}", space.name)
            }
        }
        MentionItem::Bot { slug, .. } => format!("@{slug}"),
        MentionItem::WholeFolder { .. } => String::new(),
        MentionItem::Space(_) => String::new(),
    }
}

/// The query after walking into `item`'s folder: its path and a `/`.
pub fn walk_query(item: &MentionItem) -> Option<String> {
    match item {
        MentionItem::Folder { entry, .. } => Some(format!("{}/", visible_path(&entry.path))),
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
