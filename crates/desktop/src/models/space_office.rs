//! The Office Space page (docs/features/office.md): its wire shape and rules, ported from the web
//! `officeModel.ts` and `usePageDrafts.ts`, plus the block editor's edits and the page's state.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::AgentSummary;
use super::space_build::ThreadMessages;
use super::space_pages::Load;

pub const MAX_COLUMNS: usize = 12;
pub const MAX_ROWS: usize = 200;
pub const MAX_TAGS: usize = 10;
pub const MAX_TAG_CHARS: usize = 40;
/// An edit saves this long after typing stops (web `SAVE_DELAY_MS`).
pub const SAVE_DELAY_MS: u64 = 900;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSummary {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub trashed: bool,
    /// The bot that wrote the page; `None` for the operator.
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    #[serde(flatten)]
    pub summary: PageSummary,
    #[serde(default)]
    pub properties: PageProperties,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub conversation_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageProperties {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ship_date: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableBlock>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableBlock {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub columns: Vec<TableColumn>,
    #[serde(default)]
    pub rows: Vec<TableRow>,
    #[serde(default = "table_view")]
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
}

fn table_view() -> String {
    "table".to_owned()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    pub id: String,
    #[serde(default)]
    pub cells: BTreeMap<String, String>,
}

/// `PATCH /api/spaces/office/pages/:id`: only the fields sent change.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PagePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<PageProperties>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Block>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trashed: Option<bool>,
}

impl PagePatch {
    /// The later edit wins field by field.
    fn merge(&mut self, later: PagePatch) {
        if later.title.is_some() {
            self.title = later.title;
        }
        if later.properties.is_some() {
            self.properties = later.properties;
        }
        if later.blocks.is_some() {
            self.blocks = later.blocks;
        }
        if later.trashed.is_some() {
            self.trashed = later.trashed;
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PageList {
    #[serde(default)]
    pub items: Vec<PageSummary>,
}

pub const STATUSES: [(&str, &str); 4] =
    [("not_started", "Not started"), ("in_progress", "In progress"), ("in_review", "In review"), ("done", "Done")];

pub fn status_label(status: &str) -> &'static str {
    STATUSES.iter().find(|(id, _)| *id == status).map_or("Empty", |(_, label)| label)
}

pub fn section_label(section: &str) -> &'static str {
    if section == "private" { "Private" } else { "Team" }
}

pub fn page_title(title: &str) -> String {
    let t = title.trim();
    if t.is_empty() { "Untitled".to_owned() } else { t.to_owned() }
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn new_table() -> TableBlock {
    let (name, kind) = (new_id(), new_id());
    TableBlock {
        name: "Table".to_owned(),
        columns: vec![TableColumn { id: name, name: "Name".to_owned() }, TableColumn { id: kind.clone(), name: "Type".to_owned() }],
        rows: Vec::new(),
        view: "table".to_owned(),
        group_by: Some(kind),
    }
}

pub fn new_block(kind: &str, text: &str) -> Block {
    Block {
        id: new_id(),
        kind: kind.to_owned(),
        text: text.to_owned(),
        checked: (kind == "todo").then_some(false),
        table: (kind == "table").then(new_table),
    }
}

/// Turns a block into another kind, keeping its id and text; a table starts empty.
pub fn convert_block(block: &Block, kind: &str) -> Block {
    if kind == "table" {
        return Block { id: block.id.clone(), kind: kind.to_owned(), text: String::new(), checked: None, table: Some(new_table()) };
    }
    Block {
        id: block.id.clone(),
        kind: kind.to_owned(),
        text: block.text.clone(),
        checked: (kind == "todo").then_some(false),
        table: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashOption {
    pub kind: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const SLASH_OPTIONS: [SlashOption; 5] = [
    SlashOption { kind: "paragraph", label: "Text", hint: "Start writing plain text" },
    SlashOption { kind: "heading", label: "Heading", hint: "A section heading" },
    SlashOption { kind: "todo", label: "To-do list", hint: "Track tasks with a checklist" },
    SlashOption { kind: "callout", label: "Callout", hint: "Make a note stand out" },
    SlashOption { kind: "table", label: "Table view", hint: "Add a database table" },
];

/// The block menu for a block's text, or `None` when the text is not a `/` command.
pub fn slash_matches(text: &str) -> Option<Vec<SlashOption>> {
    let query = text.strip_prefix('/')?;
    if text.contains('\n') {
        return None;
    }
    let q = query.trim().to_lowercase();
    Some(SLASH_OPTIONS.into_iter().filter(|o| q.is_empty() || o.label.to_lowercase().contains(&q) || o.kind.contains(&q)).collect())
}

/// Which block takes the caret after an edit, and whether at its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    pub id: String,
    pub at_end: bool,
}

fn index_of(blocks: &[Block], id: &str) -> Option<usize> {
    blocks.iter().position(|b| b.id == id)
}

/// Enter in a block with the selection `start..end` (byte offsets): an empty to-do, heading or
/// callout turns back into text; otherwise the block splits there, a to-do continuing as a to-do
/// and anything else as text.
pub fn split_block(blocks: &[Block], id: &str, start: usize, end: usize) -> Option<(Vec<Block>, Focus)> {
    let index = index_of(blocks, id)?;
    let block = &blocks[index];
    let mut next = blocks.to_vec();
    if block.text.is_empty() && block.kind != "paragraph" {
        next[index] = convert_block(block, "paragraph");
        return Some((next, Focus { id: id.to_owned(), at_end: true }));
    }
    let start = floor_char(&block.text, start.min(block.text.len()));
    let end = floor_char(&block.text, end.clamp(start, block.text.len()));
    let created = new_block(if block.kind == "todo" { "todo" } else { "paragraph" }, &block.text[end..]);
    next[index].text = block.text[..start].to_owned();
    let focus = Focus { id: created.id.clone(), at_end: false };
    next.insert(index + 1, created);
    Some((next, focus))
}

fn floor_char(text: &str, mut at: usize) -> usize {
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Backspace in an empty block: a to-do, heading or callout turns back into text; empty text is
/// removed (unless it is the only block) and the caret moves to the end of the text block above.
pub fn backspace_empty(blocks: &[Block], id: &str) -> Option<(Vec<Block>, Option<Focus>)> {
    let index = index_of(blocks, id)?;
    let block = &blocks[index];
    if !block.text.is_empty() || block.kind == "table" {
        return None;
    }
    let mut next = blocks.to_vec();
    if block.kind != "paragraph" {
        next[index] = convert_block(block, "paragraph");
        return Some((next, Some(Focus { id: id.to_owned(), at_end: true })));
    }
    if blocks.len() <= 1 {
        return None;
    }
    let (next, focus) = remove_block(blocks, id)?;
    Some((next, focus))
}

/// Removes a block; the caret goes to the end of the nearest text block above.
pub fn remove_block(blocks: &[Block], id: &str) -> Option<(Vec<Block>, Option<Focus>)> {
    let index = index_of(blocks, id)?;
    let focus = blocks[..index].iter().rev().find(|b| b.kind != "table").map(|b| Focus { id: b.id.clone(), at_end: true });
    let mut next = blocks.to_vec();
    next.remove(index);
    Some((next, focus))
}

/// Adds a text block after `id` (or at the end), focused.
pub fn insert_after(blocks: &[Block], id: Option<&str>) -> (Vec<Block>, Focus) {
    let created = new_block("paragraph", "");
    let at = id.and_then(|id| index_of(blocks, id)).map_or(blocks.len(), |i| i + 1);
    let focus = Focus { id: created.id.clone(), at_end: false };
    let mut next = blocks.to_vec();
    next.insert(at, created);
    (next, focus)
}

/// The block menu's choice: the block becomes that kind with its `/` text cleared; a table
/// cannot take the caret, so a text block follows it.
pub fn choose_kind(blocks: &[Block], id: &str, kind: &str) -> Option<(Vec<Block>, Focus)> {
    let index = index_of(blocks, id)?;
    let cleared = Block { text: String::new(), ..blocks[index].clone() };
    let mut next = blocks.to_vec();
    next[index] = convert_block(&cleared, kind);
    if kind == "table" {
        let after = new_block("paragraph", "");
        let focus = Focus { id: after.id.clone(), at_end: false };
        next.insert(index + 1, after);
        return Some((next, focus));
    }
    Some((next, Focus { id: id.to_owned(), at_end: true }))
}

pub fn add_column(table: &mut TableBlock) {
    if table.columns.len() < MAX_COLUMNS {
        table.columns.push(TableColumn { id: new_id(), name: String::new() });
    }
}

/// Adds a row; on a board, the row takes its column's value.
pub fn add_row(table: &mut TableBlock, group_value: Option<&str>) {
    if table.rows.len() >= MAX_ROWS {
        return;
    }
    let mut cells = BTreeMap::new();
    if let (Some(column), Some(value)) = (group_column(table), group_value.filter(|v| !v.is_empty())) {
        cells.insert(column, value.to_owned());
    }
    table.rows.push(TableRow { id: new_id(), cells });
}

/// The column a board groups by: `groupBy`, else the second column, else the first.
pub fn group_column(table: &TableBlock) -> Option<String> {
    table.group_by.clone().or_else(|| table.columns.get(1).or(table.columns.first()).map(|c| c.id.clone()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardGroup {
    /// The group's value; empty for No value.
    pub key: String,
    pub label: String,
    pub rows: Vec<TableRow>,
}

/// Board columns: one per value of the group column in first-seen order, then "No value".
pub fn board_groups(table: &TableBlock) -> Vec<BoardGroup> {
    let column = group_column(table);
    let mut groups: Vec<BoardGroup> = Vec::new();
    let mut empty = Vec::new();
    for row in &table.rows {
        let value = column.as_ref().and_then(|c| row.cells.get(c)).map(|v| v.trim().to_owned()).unwrap_or_default();
        if value.is_empty() {
            empty.push(row.clone());
        } else if let Some(g) = groups.iter_mut().find(|g| g.key == value) {
            g.rows.push(row.clone());
        } else {
            groups.push(BoardGroup { key: value.clone(), label: value, rows: vec![row.clone()] });
        }
    }
    if !empty.is_empty() || groups.is_empty() {
        groups.push(BoardGroup { key: String::new(), label: "No value".to_owned(), rows: empty });
    }
    groups
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageNode {
    pub page: PageSummary,
    pub children: Vec<PageNode>,
}

/// The live tree of one section: pages not in Trash whose ancestors are not either.
pub fn section_tree(pages: &[PageSummary], section: &str) -> Vec<PageNode> {
    fn build(pages: &[PageSummary], parent: Option<&str>, depth: usize) -> Vec<PageNode> {
        if depth > 32 {
            return Vec::new();
        }
        pages
            .iter()
            .filter(|p| !p.trashed && p.parent_id.as_deref() == parent)
            .map(|p| PageNode { page: p.clone(), children: build(pages, Some(&p.id), depth + 1) })
            .collect()
    }
    build(pages, None, 0).into_iter().filter(|n| n.page.section == section).collect()
}

/// Pages in Trash themselves (their children went along and are not listed).
pub fn trashed_pages(pages: &[PageSummary]) -> Vec<&PageSummary> {
    pages.iter().filter(|p| p.trashed).collect()
}

/// Whether the page and every ancestor are out of Trash.
pub fn is_live(pages: &[PageSummary], id: &str) -> bool {
    let mut current = pages.iter().find(|p| p.id == id);
    if current.is_none() {
        return false;
    }
    for _ in 0..64 {
        match current {
            Some(p) if p.trashed => return false,
            Some(p) => current = p.parent_id.as_deref().and_then(|pid| pages.iter().find(|q| q.id == pid)),
            None => return true,
        }
    }
    true
}

/// Ancestors, top first, for the breadcrumb.
pub fn ancestors<'a>(pages: &'a [PageSummary], id: &str) -> Vec<&'a PageSummary> {
    let mut out: Vec<&PageSummary> = Vec::new();
    let mut parent = pages.iter().find(|p| p.id == id).and_then(|p| p.parent_id.clone());
    while let Some(pid) = parent {
        let Some(page) = pages.iter().find(|p| p.id == pid) else { break };
        if out.iter().any(|p| p.id == page.id) {
            break;
        }
        out.insert(0, page);
        parent = page.parent_id.clone();
    }
    out
}

/// Home: the twelve most recently edited live pages.
pub fn recent_pages(pages: &[PageSummary]) -> Vec<&PageSummary> {
    let mut live: Vec<&PageSummary> = pages.iter().filter(|p| is_live(pages, &p.id)).collect();
    live.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    live.truncate(12);
    live
}

/// The tree's Search: pages out of Trash whose title contains the query, ignoring case.
pub fn search_pages<'a>(pages: &'a [PageSummary], query: &str) -> Vec<&'a PageSummary> {
    let q = query.trim().to_lowercase();
    pages.iter().filter(|p| !p.trashed && page_title(&p.title).to_lowercase().contains(&q)).collect()
}

/// Tags typed as a comma list: trimmed, at most 40 characters each, at most 10.
pub fn parse_tags(text: &str) -> Vec<String> {
    text.split(',')
        .map(|t| t.trim().chars().take(MAX_TAG_CHARS).collect::<String>())
        .filter(|t| !t.is_empty())
        .take(MAX_TAGS)
        .collect()
}

/// The Ship date as typed: a real `YYYY-MM-DD` day, or empty for none.
pub fn parse_ship_date(text: &str) -> Result<Option<String>, &'static str> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .map(|d| Some(d.format("%Y-%m-%d").to_string()))
        .map_err(|_| "Use a date like 2026-12-02.")
}

/// "Edited 2m ago" from an RFC 3339 time.
pub fn edited_ago(iso: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let minutes = ((now - then.with_timezone(&chrono::Utc)).num_seconds().max(0) as f64 / 60.0).round() as i64;
    if minutes < 1 {
        return "Edited just now".to_owned();
    }
    if minutes < 60 {
        return format!("Edited {minutes}m ago");
    }
    let hours = (minutes as f64 / 60.0).round() as i64;
    if hours < 24 {
        return format!("Edited {hours}h ago");
    }
    format!("Edited {}", then.format("%-d %b"))
}

const PAGE_HEADER: &str = "[Office page: ";

/// The operator's own words, without the page line the server adds for Main.
pub fn strip_page_header(content: &str) -> &str {
    if !content.starts_with(PAGE_HEADER) {
        return content;
    }
    match content.find("\n\n") {
        Some(at) => &content[at + 2..],
        None => content,
    }
}

/// The page id in an Office page link (`/spaces/office/<id>`), if it is one.
pub fn office_link_page_id(href: &str) -> Option<String> {
    let rest = href.strip_prefix("/spaces/office/")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#']) {
        return None;
    }
    percent_decode(rest)
}

/// Where a link clicked in a chat or feed message goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageLink {
    /// An Office page link: the app opens the page in Office.
    OfficePage(String),
    /// An `http(s)` link: the system browser opens it.
    External,
    /// Anything else does nothing.
    Ignored,
}

/// Classifies a link clicked in a message.
pub fn message_link(href: &str) -> MessageLink {
    if let Some(id) = office_link_page_id(href) {
        MessageLink::OfficePage(id)
    } else if href.starts_with("http://") || href.starts_with("https://") {
        MessageLink::External
    } else {
        MessageLink::Ignored
    }
}

/// Decodes `%XX` escapes; `None` when one is malformed or the result is not UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The team a page names (Owner, Reviewer, who wrote it): Main first, as `(id, name)`.
pub fn office_team(agents: &[AgentSummary]) -> Vec<(String, String)> {
    let main = agents.iter().find(|a| a.id == "main").map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Dino".to_owned());
    std::iter::once(("main".to_owned(), main))
        .chain(agents.iter().filter(|a| a.id != "main").map(|a| (a.id.clone(), a.name.clone())))
        .collect()
}

/// Autosave (docs/features/office.md, Saving): each page keeps its own draft, what was typed
/// wins over a refetch until saved, saves go one at a time, and a failed save stays to be sent
/// again on the next edit or flush.
#[derive(Debug, Clone, Default)]
pub struct PageDrafts {
    drafts: BTreeMap<String, (PagePatch, u64)>,
    sending: Option<SaveTicket>,
    version: u64,
}

/// A save in flight: the page and the draft version it carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveTicket {
    pub id: String,
    version: u64,
}

impl PageDrafts {
    pub fn edit(&mut self, id: &str, patch: PagePatch) {
        self.version += 1;
        let entry = self.drafts.entry(id.to_owned()).or_default();
        entry.0.merge(patch);
        entry.1 = self.version;
    }

    /// The next draft to save, when no save is out.
    pub fn next_to_send(&mut self) -> Option<(String, PagePatch, SaveTicket)> {
        if self.sending.is_some() {
            return None;
        }
        let (id, (patch, version)) = self.drafts.iter().next()?;
        let ticket = SaveTicket { id: id.clone(), version: *version };
        self.sending = Some(ticket.clone());
        Some((id.clone(), patch.clone(), ticket))
    }

    /// A save landed: its draft goes unless something was typed since it left.
    pub fn saved(&mut self, ticket: SaveTicket) {
        if self.drafts.get(&ticket.id).is_some_and(|(_, v)| *v == ticket.version) {
            self.drafts.remove(&ticket.id);
        }
        self.sending = None;
    }

    pub fn failed(&mut self, _ticket: SaveTicket) {
        self.sending = None;
    }

    pub fn draft(&self, id: &str) -> Option<&PagePatch> {
        self.drafts.get(id).map(|(p, _)| p)
    }

    pub fn saving(&self, id: &str) -> bool {
        self.drafts.contains_key(id) || self.sending.as_ref().is_some_and(|t| t.id == id)
    }

    pub fn has_unsent(&self) -> bool {
        !self.drafts.is_empty()
    }

    /// The page as the operator sees it: the server's copy with any draft on top.
    pub fn with_draft(&self, page: &Page) -> Page {
        let mut shown = page.clone();
        if let Some(patch) = self.draft(&page.summary.id) {
            if let Some(t) = &patch.title {
                shown.summary.title = t.clone();
            }
            if let Some(p) = &patch.properties {
                shown.properties = p.clone();
            }
            if let Some(b) = &patch.blocks {
                shown.blocks = b.clone();
            }
            if let Some(t) = patch.trashed {
                shown.summary.trashed = t;
            }
        }
        shown
    }
}

/// What the center shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfficeView {
    #[default]
    Home,
    Trash,
    Page,
}

#[derive(Debug, Clone, Default)]
pub struct OfficePageData {
    pub loaded: bool,
    pub error: Option<String>,
    pub pages: Vec<PageSummary>,
    pub view: OfficeView,
    pub open_id: Option<String>,
    pub page: Load<Page>,
    pub drafts: PageDrafts,
    /// The open page's conversation with Main.
    pub thread: ThreadMessages,
    /// A create, trash, restore, delete or ask in flight.
    pub busy: bool,
    pub action_error: Option<String>,
    /// The last save's error; the draft stays and is sent again.
    pub save_error: Option<String>,
    pub sent: super::space_pages::SentCount,
    /// The last question to Dino that failed; shown in Dino's panel only.
    pub ask_error: Option<String>,
    /// The block whose `/` menu is open, and the highlighted option.
    pub slash: Option<(String, usize)>,
}

impl OfficePageData {
    /// The open page as the operator sees it, draft included.
    pub fn shown_page(&self) -> Option<Page> {
        let page = self.page.ready()?;
        (Some(page.summary.id.as_str()) == self.open_id.as_deref()).then(|| self.drafts.with_draft(page))
    }

    pub fn open_page(&mut self, id: &str) {
        if self.open_id.as_deref() != Some(id) {
            self.page = Load::Loading;
            self.thread = ThreadMessages::default();
        }
        self.open_id = Some(id.to_owned());
        self.view = OfficeView::Page;
        self.action_error = None;
    }

    pub fn show(&mut self, view: OfficeView) {
        self.view = view;
        if view != OfficeView::Page {
            self.open_id = None;
            self.page = Load::Idle;
            self.thread = ThreadMessages::default();
        }
    }

    /// Whether Main is working on the open page's conversation.
    pub fn working(&self) -> bool {
        super::space_build::turn_active(self.thread.state.as_ref(), None)
    }
}

#[cfg(test)]
#[path = "space_office_tests.rs"]
mod tests;
