use serde_json::json;

use super::*;

fn page(id: &str, parent: Option<&str>) -> PageSummary {
    PageSummary {
        id: id.to_owned(),
        parent_id: parent.map(str::to_owned),
        section: "team".to_owned(),
        title: id.to_owned(),
        updated_at: "2026-11-01T00:00:00Z".to_owned(),
        ..Default::default()
    }
}

fn text_block(id: &str, kind: &str, text: &str) -> Block {
    Block { id: id.to_owned(), kind: kind.to_owned(), text: text.to_owned(), ..Default::default() }
}

fn ids(blocks: &[Block]) -> Vec<(&str, &str, &str)> {
    blocks.iter().map(|b| (b.id.as_str(), b.kind.as_str(), b.text.as_str())).collect()
}

// Ported from web officeModel.test.ts.

#[test]
fn the_tree_leaves_out_pages_in_trash_with_their_children() {
    let mut old = page("old", None);
    old.trashed = true;
    let mut mine = page("mine", None);
    mine.section = "private".to_owned();
    let pages = vec![page("product", None), page("notes", Some("product")), old, page("old-child", Some("old")), mine];
    let team = section_tree(&pages, "team");
    assert_eq!(team.iter().map(|n| n.page.id.as_str()).collect::<Vec<_>>(), ["product"]);
    assert_eq!(team[0].children.iter().map(|n| n.page.id.as_str()).collect::<Vec<_>>(), ["notes"]);
    assert_eq!(section_tree(&pages, "private").iter().map(|n| n.page.id.as_str()).collect::<Vec<_>>(), ["mine"]);
    assert_eq!(trashed_pages(&pages).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["old"]);
    assert!(!is_live(&pages, "old-child"));
    assert!(is_live(&pages, "notes"));
    assert!(!is_live(&pages, "missing"));
    assert_eq!(ancestors(&pages, "notes").iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["product"]);
}

#[test]
fn the_slash_menu_filters_by_what_follows_the_slash() {
    assert!(slash_matches("hello").is_none());
    assert_eq!(slash_matches("/").map(|o| o.len()), Some(5));
    assert_eq!(slash_matches("/tab").unwrap().iter().map(|o| o.kind).collect::<Vec<_>>(), ["table"]);
    assert_eq!(slash_matches("/to").unwrap().iter().map(|o| o.kind).collect::<Vec<_>>(), ["todo"]);
    assert!(slash_matches("/a\nb").is_none());
}

#[test]
fn a_board_groups_rows_by_the_group_column_with_no_value_last() {
    let table: TableBlock = serde_json::from_value(json!({
        "name": "Changes",
        "columns": [{ "id": "name", "name": "Name" }, { "id": "kind", "name": "Type" }],
        "rows": [
            { "id": "1", "cells": { "name": "Upload", "kind": "Fix" } },
            { "id": "2", "cells": { "name": "Board", "kind": "Feature" } },
            { "id": "3", "cells": { "name": "IME", "kind": "Fix" } },
            { "id": "4", "cells": { "name": "Later" } }
        ],
        "view": "board"
    }))
    .unwrap();
    let groups = board_groups(&table);
    assert_eq!(
        groups.iter().map(|g| (g.label.as_str(), g.rows.len())).collect::<Vec<_>>(),
        [("Fix", 2), ("Feature", 1), ("No value", 1)]
    );
    let empty = TableBlock { rows: vec![], ..table };
    assert_eq!(board_groups(&empty).iter().map(|g| g.label.as_str()).collect::<Vec<_>>(), ["No value"]);
}

#[test]
fn the_page_line_the_server_adds_is_not_shown_back() {
    assert_eq!(strip_page_header("[Office page: p1 | Title: Notes]\n\nHi"), "Hi");
    assert_eq!(strip_page_header("Plain"), "Plain");
    assert_eq!(strip_page_header("[Office page: p1 | Title: Q1] plan]\n\nShorter?"), "Shorter?");
}

#[test]
fn an_office_page_link_names_its_page() {
    assert_eq!(office_link_page_id("/spaces/office/p1").as_deref(), Some("p1"));
    assert_eq!(office_link_page_id("/spaces/office/p%201/").as_deref(), Some("p 1"));
    assert_eq!(office_link_page_id("/spaces/office"), None);
    assert_eq!(office_link_page_id("/spaces/office/p1/edit"), None);
    assert_eq!(office_link_page_id("/board"), None);
}

#[test]
fn a_message_link_opens_an_office_page_in_the_app_and_only_web_links_outside() {
    assert_eq!(message_link("/spaces/office/p1"), MessageLink::OfficePage("p1".to_owned()));
    assert_eq!(message_link("https://example.com/a"), MessageLink::External);
    assert_eq!(message_link("http://localhost:7777/x"), MessageLink::External);
    assert_eq!(message_link("/spaces/office/p1/edit"), MessageLink::Ignored);
    assert_eq!(message_link("/board"), MessageLink::Ignored);
    assert_eq!(message_link("file:///etc/passwd"), MessageLink::Ignored);
    assert_eq!(message_link("javascript:alert(1)"), MessageLink::Ignored);
}

// The wire shape and the desktop page's own rules.

#[test]
fn reads_and_writes_the_page_route_shape() {
    let p: Page = serde_json::from_value(json!({
        "id": "p1", "parentId": null, "section": "team", "title": "Release notes", "trashed": false,
        "createdBy": "office-writer", "createdAt": "2026-11-01T00:00:00Z", "updatedAt": "2026-11-30T10:00:00Z",
        "properties": { "status": "in_review", "owner": "office-writer", "tags": ["Release"], "shipDate": "2026-12-02" },
        "blocks": [
            { "id": "b1", "type": "heading", "text": "What's new" },
            { "id": "b2", "type": "todo", "text": "Ship", "checked": true },
            { "id": "b3", "type": "table", "text": "", "table": { "name": "T", "columns": [], "rows": [], "view": "table" } }
        ],
        "conversationId": null
    }))
    .unwrap();
    assert_eq!(p.summary.created_by.as_deref(), Some("office-writer"));
    assert_eq!(p.properties.ship_date.as_deref(), Some("2026-12-02"));
    assert!(p.blocks[1].checked == Some(true));
    let patch = PagePatch { blocks: Some(p.blocks.clone()), ..Default::default() };
    let sent = serde_json::to_value(&patch).unwrap();
    assert_eq!(sent["blocks"][0]["type"], "heading");
    assert!(sent.get("title").is_none(), "only the fields sent change");
    let props = serde_json::to_value(&p.properties).unwrap();
    assert_eq!(props["shipDate"], "2026-12-02");
    assert!(props.get("reviewer").is_none());
}

#[test]
fn enter_splits_a_block_and_a_todo_continues_as_a_todo() {
    let blocks = vec![text_block("a", "todo", "Ship it now")];
    let (next, focus) = split_block(&blocks, "a", 7, 7).unwrap();
    assert_eq!(next[0].text, "Ship it");
    assert_eq!((next[1].kind.as_str(), next[1].text.as_str()), ("todo", " now"));
    assert_eq!(focus, Focus { id: next[1].id.clone(), at_end: false });

    let blocks = vec![text_block("h", "heading", "Title")];
    let (next, _) = split_block(&blocks, "h", 5, 5).unwrap();
    assert_eq!(next[1].kind, "paragraph", "anything else continues as text");

    // A selection is replaced by the split.
    let blocks = vec![text_block("p", "paragraph", "abcdef")];
    let (next, _) = split_block(&blocks, "p", 2, 4).unwrap();
    assert_eq!((next[0].text.as_str(), next[1].text.as_str()), ("ab", "ef"));
}

#[test]
fn enter_or_backspace_in_an_empty_styled_block_turns_it_into_text() {
    for kind in ["todo", "heading", "callout"] {
        let blocks = vec![text_block("a", kind, "")];
        let (next, focus) = split_block(&blocks, "a", 0, 0).unwrap();
        assert_eq!(ids(&next), [("a", "paragraph", "")]);
        assert_eq!(focus, Focus { id: "a".to_owned(), at_end: true });
        let (next, _) = backspace_empty(&blocks, "a").unwrap();
        assert_eq!(ids(&next), [("a", "paragraph", "")]);
    }
}

#[test]
fn backspace_in_empty_text_removes_it_and_moves_to_the_text_above() {
    let blocks = vec![text_block("a", "paragraph", "One"), table_block("t"), text_block("b", "paragraph", "")];
    let (next, focus) = backspace_empty(&blocks, "b").unwrap();
    assert_eq!(next.len(), 2);
    assert_eq!(focus, Some(Focus { id: "a".to_owned(), at_end: true }), "tables are skipped");
    // The last block stays.
    assert!(backspace_empty(&[text_block("a", "paragraph", "")], "a").is_none());
    // Not empty: nothing happens.
    assert!(backspace_empty(&[text_block("a", "paragraph", "x"), text_block("b", "paragraph", "")], "a").is_none());
}

fn table_block(id: &str) -> Block {
    Block { id: id.to_owned(), kind: "table".to_owned(), table: Some(new_table()), ..Default::default() }
}

#[test]
fn choosing_a_block_kind_keeps_the_block_and_a_table_gets_text_after_it() {
    let blocks = vec![text_block("a", "paragraph", "/to")];
    let (next, focus) = choose_kind(&blocks, "a", "todo").unwrap();
    assert_eq!(ids(&next), [("a", "todo", "")]);
    assert_eq!(next[0].checked, Some(false));
    assert_eq!(focus.id, "a");

    let (next, focus) = choose_kind(&blocks, "a", "table").unwrap();
    assert_eq!(next.len(), 2);
    assert_eq!(next[0].kind, "table");
    assert_eq!(next[0].table.as_ref().map(|t| t.columns.len()), Some(2));
    assert_eq!(next[0].table.as_ref().and_then(|t| t.group_by.clone()), next[0].table.as_ref().map(|t| t.columns[1].id.clone()));
    assert_eq!((next[1].kind.as_str(), focus.id.as_str()), ("paragraph", next[1].id.as_str()));
}

#[test]
fn tables_cap_columns_and_rows_and_board_new_rows_take_the_group_value() {
    let mut t = new_table();
    for _ in 0..20 {
        add_column(&mut t);
    }
    assert_eq!(t.columns.len(), MAX_COLUMNS);
    for _ in 0..250 {
        add_row(&mut t, None);
    }
    assert_eq!(t.rows.len(), MAX_ROWS);
    let mut t = new_table();
    let group = t.group_by.clone().unwrap();
    add_row(&mut t, Some("Fix"));
    assert_eq!(t.rows[0].cells.get(&group).map(String::as_str), Some("Fix"));
}

#[test]
fn tags_are_split_on_commas_trimmed_and_capped() {
    let many = (0..15).map(|i| format!("t{i}")).collect::<Vec<_>>().join(",");
    assert_eq!(parse_tags(&many).len(), 10);
    assert_eq!(parse_tags(" Release , , Web app "), ["Release", "Web app"]);
    assert_eq!(parse_tags(&"x".repeat(50))[0].chars().count(), 40);
}

#[test]
fn edited_ago_reads_like_the_web() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-30T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
    assert_eq!(edited_ago("2026-11-30T11:59:40Z", now), "Edited just now");
    assert_eq!(edited_ago("2026-11-30T11:58:00Z", now), "Edited 2m ago");
    assert_eq!(edited_ago("2026-11-30T09:00:00Z", now), "Edited 3h ago");
    assert_eq!(edited_ago("2026-11-25T09:00:00Z", now), "Edited 25 Nov");
    assert_eq!(edited_ago("nonsense", now), "");
}

#[test]
fn drafts_save_one_at_a_time_and_keep_what_was_typed_since() {
    let mut d = PageDrafts::default();
    d.edit("p1", PagePatch { title: Some("A".into()), ..Default::default() });
    d.edit("p1", PagePatch { blocks: Some(vec![]), ..Default::default() });
    let (id, patch, ticket) = d.next_to_send().unwrap();
    assert_eq!(id, "p1");
    assert_eq!(patch.title.as_deref(), Some("A"));
    assert!(patch.blocks.is_some(), "edits merge");
    assert!(d.next_to_send().is_none(), "one save at a time");
    assert!(d.saving("p1"));

    // Typed again while the save was out: the draft stays after the save lands.
    d.edit("p1", PagePatch { title: Some("AB".into()), ..Default::default() });
    d.saved(ticket);
    assert_eq!(d.draft("p1").and_then(|p| p.title.clone()).as_deref(), Some("AB"));
    let (_, _, ticket) = d.next_to_send().unwrap();
    d.saved(ticket);
    assert!(d.draft("p1").is_none());
    assert!(!d.saving("p1"));
}

#[test]
fn a_failed_save_stays_with_its_page_and_is_sent_again() {
    let mut d = PageDrafts::default();
    d.edit("p1", PagePatch { title: Some("A".into()), ..Default::default() });
    d.edit("p2", PagePatch { title: Some("B".into()), ..Default::default() });
    let (first, _, ticket) = d.next_to_send().unwrap();
    d.failed(ticket);
    assert!(d.draft(&first).is_some());
    assert!(d.next_to_send().is_some(), "sent again on the next flush");
}

#[test]
fn the_page_shown_is_the_server_copy_with_the_draft_on_top() {
    let mut d = PageDrafts::default();
    let server = Page { summary: page("p1", None), ..Default::default() };
    d.edit("p1", PagePatch { title: Some("Mine".into()), ..Default::default() });
    let shown = d.with_draft(&server);
    assert_eq!(shown.summary.title, "Mine");
    assert_eq!(d.with_draft(&Page { summary: page("p2", None), ..Default::default() }).summary.title, "p2");
}

#[test]
fn the_team_lists_main_first() {
    let agents: Vec<crate::models::AgentSummary> = serde_json::from_value(json!([
        { "id": "office-writer", "name": "Writer" },
        { "id": "main", "name": "Dino" }
    ]))
    .unwrap();
    let team = office_team(&agents);
    assert_eq!(team.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["main", "office-writer"]);
    assert_eq!(office_team(&[])[0], ("main".to_owned(), "Dino".to_owned()));
}

#[test]
fn home_lists_the_twelve_latest_live_pages() {
    let mut pages: Vec<PageSummary> = (0..15)
        .map(|i| PageSummary { updated_at: format!("2026-11-{:02}T00:00:00Z", i + 1), ..page(&format!("p{i}"), None) })
        .collect();
    pages[14].trashed = true;
    let recent = recent_pages(&pages);
    assert_eq!(recent.len(), 12);
    assert_eq!(recent[0].id, "p13");
    assert_eq!(search_pages(&pages, "P1").len(), 5, "p1, p10–p13; p14 is in Trash");
}

#[test]
fn the_ship_date_is_a_real_day_or_empty() {
    assert_eq!(parse_ship_date(" 2026-12-02 "), Ok(Some("2026-12-02".to_owned())));
    assert_eq!(parse_ship_date(""), Ok(None));
    assert!(parse_ship_date("2026-02-30").is_err());
    assert!(parse_ship_date("2 Dec").is_err());
}
