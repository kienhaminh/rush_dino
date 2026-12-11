use super::*;
use crate::models::spaces::{Load, SpaceTree};

fn data() -> SpacesData {
    let space = FolderSpace {
        id: "s1".into(),
        name: "RushDino app".into(),
        ..Default::default()
    };
    let entry = |path: &str, kind: FileKind, at: &str| TreeEntry {
        path: path.into(),
        kind,
        modified_at: Some(at.into()),
        ..Default::default()
    };
    let tree = SpaceTree {
        entries: vec![
            entry("assets", FileKind::Folder, "2026-12-01T00:00:00Z"),
            entry("assets/hero.png", FileKind::Image, "2026-12-04T00:00:00Z"),
            entry("assets/designs", FileKind::Folder, "2026-12-02T00:00:00Z"),
            entry(
                "Design system.canvas",
                FileKind::Canvas,
                "2026-12-03T00:00:00Z",
            ),
            entry("Demo script.md", FileKind::Doc, "2026-12-05T00:00:00Z"),
        ],
        ..Default::default()
    };
    let mut data = SpacesData {
        list: vec![space],
        ..Default::default()
    };
    data.trees.insert("s1".into(), Load::Ready(tree));
    data
}

#[test]
fn finds_the_query_the_cursor_ends() {
    assert_eq!(mention_query("Ask @de", 7), Some((4, "de")));
    assert_eq!(mention_query("@", 1), Some((0, "")));
    assert_eq!(
        mention_query("mail a@b.com", 12),
        None,
        "an @ inside a word is not a tag"
    );
    assert_eq!(
        mention_query("@de now", 7),
        None,
        "the query ended at the space"
    );
    assert_eq!(mention_query("Use @assets/", 12), Some((4, "assets/")));
}

#[test]
fn offers_recent_files_then_folders_then_spaces() {
    let list = mention_items(&data(), "de");
    let labels: Vec<String> = list.items.iter().map(MentionItem::token_label).collect();
    assert_eq!(
        labels,
        ["Demo script.md", "Design system.canvas", "designs/"]
    );
    let all = mention_items(&data(), "");
    assert!(matches!(all.items.last(), Some(MentionItem::Space(s)) if s.name == "RushDino app"));
    assert_eq!(item_place(&list.items[2]), "RushDino app / assets");
}

#[test]
fn walks_into_a_folder_and_can_tag_it_whole() {
    let list = mention_items(&data(), "assets/");
    assert_eq!(
        list.folder,
        Some(("RushDino app".to_owned(), "assets".to_owned()))
    );
    let labels: Vec<String> = list.items.iter().map(MentionItem::token_label).collect();
    assert_eq!(labels, ["designs/", "hero.png", "assets/"]);
    assert!(
        matches!(list.items.last(), Some(MentionItem::WholeFolder { path, .. }) if path == "assets")
    );
    assert!(list.items[0].walks_in());
    assert_eq!(
        walk_query(&list.items[0]).as_deref(),
        Some("assets/designs/")
    );
    assert!(mention_items(&data(), "nope/").items.is_empty());
}

#[test]
fn a_tag_travels_as_a_space_file_link() {
    let item = &mention_items(&data(), "hero").items[0];
    assert_eq!(
        token_reference(&item.token_id(), "@hero.png"),
        "[hero.png](rushdino://space/s1/assets%2Fhero.png)"
    );
}
