use super::*;
use crate::models::spaces::{Load, SpaceTree};

fn data() -> SpacesData {
    let space = FolderSpace {
        id: FolderSpace::PERSONAL_ID.into(),
        managed: true,
        name: "My Space".into(),
        ..Default::default()
    };
    let entry = |path: &str, kind: FileKind, at: &str| TreeEntry {
        path: format!("@local/{path}"),
        kind,
        modified_at: Some(at.into()),
        ..Default::default()
    };
    let tree = SpaceTree {
        entries: vec![
            TreeEntry {
                path: "@local".into(),
                kind: FileKind::Folder,
                ..Default::default()
            },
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
    data.trees
        .insert(FolderSpace::PERSONAL_ID.into(), Load::Ready(tree));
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
    assert!(
        all.items
            .iter()
            .all(|item| !item.token_label().contains("@local"))
    );
    assert_eq!(item_place(&all.items[0]), "My Space");
    assert_eq!(
        all.items.last().unwrap().token_id(),
        format!("{}\u{1f}@local", FolderSpace::PERSONAL_ID)
    );
    assert!(matches!(all.items.last(), Some(MentionItem::Space(s)) if s.name == "My Space"));
    assert_eq!(item_place(&list.items[2]), "My Space / assets");
}

#[test]
fn walks_into_a_folder_and_can_tag_it_whole() {
    let list = mention_items(&data(), "assets/");
    assert_eq!(
        list.folder,
        Some(("My Space".to_owned(), "assets".to_owned()))
    );
    let labels: Vec<String> = list.items.iter().map(MentionItem::token_label).collect();
    assert_eq!(labels, ["designs/", "hero.png", "assets/"]);
    assert!(
        matches!(list.items.last(), Some(MentionItem::WholeFolder { path, .. }) if path == "@local/assets")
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
        format!(
            "[hero.png](rushdino://space/{}/%40local%2Fassets%2Fhero.png)",
            FolderSpace::PERSONAL_ID
        )
    );
}

#[test]
fn a_group_mention_finds_members_by_name_or_slug_without_changing_direct_chat() {
    let bots: Vec<crate::models::AgentSummary> = serde_json::from_value(serde_json::json!([
        {"id":"a","slug":"designer","name":"Mina"},
        {"id":"b","slug":"design-review","name":"Sam"}
    ]))
    .unwrap();
    let members = vec!["a".to_owned()];
    let files = mention_items(&data(), "de");
    let result = with_members(files.clone(), &members, &bots, "de");
    assert_eq!(result.items[0].token_label(), "designer");
    assert_eq!(item_place(&result.items[0]), "@designer");
    assert_eq!(result.items[1..], files.items);
    assert_eq!(with_members(files.clone(), &[], &bots, "de"), files);
    assert_eq!(
        with_members(Default::default(), &members, &bots, "MINA")
            .items
            .len(),
        1
    );
    assert!(
        with_members(Default::default(), &members, &bots, "Sam")
            .items
            .is_empty()
    );
}
