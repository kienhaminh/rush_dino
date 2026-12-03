//! The Office Space's pages (`office_pages`): what a page may hold, Trash and restore, and
//! what a bot may write. Rules: docs/features/office.md.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::now_iso;
use crate::run_operations::SteeringInput;
use crate::runtime_state::RuntimeState;
use crate::spaces::shared::turns::{require_turn_message, submit_or_steer_turn, SpaceTurnInput};

const OFFICE_SKILL: &str = "office-writer";

#[path = "office_markdown.rs"]
mod markdown;

pub const MAX_BLOCKS: usize = 2_000;
pub const MAX_BLOCKS_BYTES: usize = 1024 * 1024;
pub const MAX_TABLE_COLUMNS: usize = 12;
pub const MAX_TABLE_ROWS: usize = 200;
pub const MAX_TAGS: usize = 10;
pub const MAX_TAG_CHARS: usize = 40;
const MAX_TITLE_CHARS: usize = 200;
const MAX_ID_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    #[default]
    Team,
    Private,
}

impl Section {
    fn as_str(self) -> &'static str {
        match self {
            Self::Team => "team",
            Self::Private => "private",
        }
    }

    fn parse(raw: &str) -> Self {
        if raw == "private" {
            Self::Private
        } else {
            Self::Team
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageStatus {
    NotStarted,
    InProgress,
    InReview,
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Properties {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<PageStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ship_date: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Paragraph,
    Heading,
    Todo,
    Callout,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TableView {
    #[default]
    Table,
    Board,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TableColumn {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TableRow {
    pub id: String,
    #[serde(default)]
    pub cells: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TableBlock {
    #[serde(default)]
    pub name: String,
    pub columns: Vec<TableColumn>,
    #[serde(default)]
    pub rows: Vec<TableRow>,
    #[serde(default)]
    pub view: TableView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: BlockKind,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableBlock>,
}

/// A page in the tree, without its blocks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSummary {
    pub id: String,
    pub parent_id: Option<String>,
    pub section: Section,
    pub title: String,
    pub trashed: bool,
    /// The bot that wrote the page; none for the operator.
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    #[serde(flatten)]
    pub summary: PageSummary,
    pub properties: Properties,
    pub blocks: Vec<Block>,
    pub conversation_id: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewPage {
    #[serde(default)]
    pub title: String,
    pub section: Option<Section>,
    pub parent_id: Option<String>,
    /// The page body in Markdown, turned into blocks.
    #[serde(default)]
    pub markdown: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PagePatch {
    pub title: Option<String>,
    pub properties: Option<Value>,
    pub blocks: Option<Value>,
    /// Replaces the blocks with this Markdown, turned into blocks.
    pub markdown: Option<String>,
    pub trashed: Option<bool>,
}

/// Who writes: the operator, or a bot by its id (its caller token's actor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer<'a> {
    Operator,
    Bot(&'a str),
}

#[derive(Clone)]
pub(crate) struct OfficeStore {
    pool: std::sync::Arc<SqlitePool>,
}

impl OfficeStore {
    pub(crate) fn new(pool: std::sync::Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub(crate) async fn list(&self) -> Result<Vec<PageSummary>> {
        list(self.pool.as_ref()).await
    }

    pub(crate) async fn get(&self, id: &str) -> Result<Page> {
        get(self.pool.as_ref(), id).await
    }

    pub(crate) async fn create(&self, input: NewPage, writer: Writer<'_>) -> Result<Page> {
        create(self.pool.as_ref(), input, writer).await
    }

    pub(crate) async fn update(&self, id: &str, patch: PagePatch, writer: Writer<'_>) -> Result<Page> {
        update(self.pool.as_ref(), id, patch, writer).await
    }

    pub(crate) async fn delete_forever(&self, id: &str) -> Result<()> {
        delete_forever(self.pool.as_ref(), id).await
    }

    pub(crate) async fn ask_about_page(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        id: &str,
        raw_message: &str,
        steering: Option<SteeringInput>,
    ) -> Result<Value> {
        ask_about_office_page(runtime, operator_id, id, raw_message, steering).await
    }
}

fn forbidden(code: &'static str, message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code,
        message: message.into(),
    }
}

/// The blocks a body names: `blocks` as sent, or `markdown` turned into blocks.
fn body_blocks(blocks: Option<Value>, markdown: Option<String>) -> Result<Option<Vec<Block>>> {
    match (blocks, markdown) {
        (Some(_), Some(_)) => Err(invalid("send blocks or markdown, not both")),
        (Some(raw), None) => check_blocks(raw).map(Some),
        (None, Some(text)) => check_block_list(markdown::to_blocks(&text)).map(Some),
        (None, None) => Ok(None),
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|err| AppError::Agent(err.to_string()))
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Validation(message.into())
}

/// Kept as typed: the title autosaves while the operator types, so a trailing space is not
/// trimmed away under the cursor.
fn check_title(title: &str) -> Result<String> {
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(invalid(format!(
            "a page title is at most {MAX_TITLE_CHARS} characters"
        )));
    }
    Ok(title.to_owned())
}

fn check_id(kind: &str, id: &str) -> Result<()> {
    if id.trim().is_empty() || id.chars().count() > MAX_ID_CHARS {
        return Err(invalid(format!(
            "{kind} id must be 1 to {MAX_ID_CHARS} characters"
        )));
    }
    Ok(())
}

/// Parses and checks a page's properties.
pub fn check_properties(raw: Value) -> Result<Properties> {
    let mut props: Properties =
        serde_json::from_value(raw).map_err(|err| invalid(format!("invalid properties: {err}")))?;
    for bot in [&mut props.owner, &mut props.reviewer] {
        if let Some(id) = bot.as_deref().map(str::trim) {
            if id.is_empty() {
                *bot = None;
            } else {
                check_id("bot", id)?;
                *bot = Some(id.to_owned());
            }
        }
    }
    props.tags = props
        .tags
        .iter()
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect();
    if props.tags.len() > MAX_TAGS {
        return Err(invalid(format!("a page has at most {MAX_TAGS} tags")));
    }
    if props
        .tags
        .iter()
        .any(|tag| tag.chars().count() > MAX_TAG_CHARS)
    {
        return Err(invalid(format!(
            "a tag is at most {MAX_TAG_CHARS} characters"
        )));
    }
    if let Some(date) = props.ship_date.as_deref() {
        if date.is_empty() {
            props.ship_date = None;
        } else if NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() {
            return Err(invalid("ship date must be YYYY-MM-DD"));
        }
    }
    Ok(props)
}

/// Parses and checks a page's blocks.
pub fn check_blocks(raw: Value) -> Result<Vec<Block>> {
    let blocks: Vec<Block> =
        serde_json::from_value(raw).map_err(|err| invalid(format!("invalid blocks: {err}")))?;
    check_block_list(blocks)
}

/// The block limits, on blocks already parsed.
fn check_block_list(blocks: Vec<Block>) -> Result<Vec<Block>> {
    if blocks.len() > MAX_BLOCKS {
        return Err(invalid(format!("a page holds at most {MAX_BLOCKS} blocks")));
    }
    for block in &blocks {
        check_id("block", &block.id)?;
        match (block.kind, &block.table) {
            (BlockKind::Table, Some(table)) => check_table(table)?,
            (BlockKind::Table, None) => return Err(invalid("a table block needs its table")),
            (_, Some(_)) => return Err(invalid("only a table block carries a table")),
            _ => {}
        }
    }
    let bytes = to_json(&blocks)?.len();
    if bytes > MAX_BLOCKS_BYTES {
        return Err(invalid("a page's blocks are at most 1 MB"));
    }
    Ok(blocks)
}

fn check_table(table: &TableBlock) -> Result<()> {
    if table.columns.is_empty() || table.columns.len() > MAX_TABLE_COLUMNS {
        return Err(invalid(format!(
            "a table has 1 to {MAX_TABLE_COLUMNS} columns"
        )));
    }
    if table.rows.len() > MAX_TABLE_ROWS {
        return Err(invalid(format!(
            "a table has at most {MAX_TABLE_ROWS} rows"
        )));
    }
    for column in &table.columns {
        check_id("column", &column.id)?;
    }
    for row in &table.rows {
        check_id("row", &row.id)?;
        if row
            .cells
            .keys()
            .any(|key| !table.columns.iter().any(|c| &c.id == key))
        {
            return Err(invalid(
                "a table cell names a column the table does not have",
            ));
        }
    }
    if let Some(group) = table.group_by.as_deref() {
        if !table.columns.iter().any(|c| c.id == group) {
            return Err(invalid(
                "a board groups by a column the table does not have",
            ));
        }
    }
    Ok(())
}

fn summary_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<PageSummary> {
    let trashed_at: Option<String> = row.try_get("trashed_at")?;
    Ok(PageSummary {
        id: row.try_get("id")?,
        parent_id: row.try_get("parent_id")?,
        section: Section::parse(&row.try_get::<String, _>("section")?),
        title: row.try_get("title")?,
        trashed: trashed_at.is_some(),
        created_by: row.try_get("created_by")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Every page, Trash included, in creation order.
pub async fn list(pool: &SqlitePool) -> Result<Vec<PageSummary>> {
    let rows = sqlx::query(
        "SELECT id, parent_id, section, title, trashed_at, created_by, created_at, updated_at \
         FROM office_pages ORDER BY created_at ASC, rowid ASC",
    )
    .fetch_all(pool)
    .await?;
    rows.iter().map(summary_from_row).collect()
}

pub async fn get(pool: &SqlitePool, id: &str) -> Result<Page> {
    let row = sqlx::query(
        "SELECT id, parent_id, section, title, properties, blocks, conversation_id, trashed_at, \
         created_by, created_at, updated_at FROM office_pages WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown office page: {id}")))?;
    let properties: String = row.try_get("properties")?;
    let blocks: String = row.try_get("blocks")?;
    Ok(Page {
        summary: summary_from_row(&row)?,
        properties: serde_json::from_str(&properties).unwrap_or_default(),
        blocks: serde_json::from_str(&blocks).unwrap_or_default(),
        conversation_id: row.try_get("conversation_id")?,
    })
}

/// Whether the page or one of its ancestors is in Trash.
pub async fn in_trash(pool: &SqlitePool, id: &str) -> Result<bool> {
    let trashed: i64 = sqlx::query_scalar(
        "WITH RECURSIVE up(id, parent_id, trashed_at) AS ( \
           SELECT id, parent_id, trashed_at FROM office_pages WHERE id = ?1 \
           UNION ALL \
           SELECT p.id, p.parent_id, p.trashed_at FROM office_pages p JOIN up ON p.id = up.parent_id \
         ) SELECT COUNT(*) FROM up WHERE trashed_at IS NOT NULL",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    Ok(trashed > 0)
}

/// A bot's page goes in Team, at the top or under a Team page (`docs/features/office.md`).
pub async fn create(pool: &SqlitePool, input: NewPage, writer: Writer<'_>) -> Result<Page> {
    let title = check_title(&input.title)?;
    let blocks = body_blocks(None, input.markdown)?.unwrap_or_default();
    let parent_id = input
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let section = match parent_id {
        Some(parent) => {
            let parent_page = get(pool, parent).await?;
            if in_trash(pool, parent).await? {
                return Err(invalid("restore the parent page from Trash first"));
            }
            parent_page.summary.section
        }
        None => input.section.unwrap_or_default(),
    };
    let created_by = match writer {
        Writer::Operator => None,
        Writer::Bot(_) if section == Section::Private => {
            return Err(forbidden(
                "private_section",
                "bots write pages in Team, not Private",
            ))
        }
        Writer::Bot(bot) => Some(bot),
    };
    let id = Uuid::new_v4().to_string();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO office_pages \
           (id, parent_id, section, title, blocks, created_by, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
    )
    .bind(&id)
    .bind(parent_id)
    .bind(section.as_str())
    .bind(&title)
    .bind(to_json(&blocks)?)
    .bind(created_by)
    .bind(&now)
    .execute(pool)
    .await?;
    get(pool, &id).await
}

/// Writes only what the patch names, so a save and a trash sent back to back never undo each
/// other. A bot changes only a page it wrote, outside Trash, and never trashes one.
pub async fn update(
    pool: &SqlitePool,
    id: &str,
    patch: PagePatch,
    writer: Writer<'_>,
) -> Result<Page> {
    let current = get(pool, id).await?;
    if let Writer::Bot(bot) = writer {
        if current.summary.created_by.as_deref() != Some(bot) {
            return Err(forbidden(
                "page_not_yours",
                "a bot changes only the pages it created",
            ));
        }
        if patch.trashed.is_some() {
            return Err(forbidden(
                "bots_do_not_trash",
                "only the operator moves pages to Trash or restores them",
            ));
        }
        if in_trash(pool, id).await? {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "page_in_trash",
                message: "the page is in Trash".into(),
            });
        }
    }
    let title = patch.title.as_deref().map(check_title).transpose()?;
    let properties = match patch.properties {
        Some(raw) => Some(to_json(&check_properties(raw)?)?),
        None => None,
    };
    let blocks = match body_blocks(patch.blocks, patch.markdown)? {
        Some(blocks) => Some(to_json(&blocks)?),
        None => None,
    };
    // Restored under a parent that is still in Trash, a page goes to the top of its section.
    let detach = match (patch.trashed, current.summary.parent_id.as_deref()) {
        (Some(false), Some(parent)) => in_trash(pool, parent).await?,
        _ => false,
    };
    sqlx::query(
        "UPDATE office_pages SET \
           title = COALESCE(?1, title), \
           properties = COALESCE(?2, properties), \
           blocks = COALESCE(?3, blocks), \
           parent_id = CASE WHEN ?4 THEN NULL ELSE parent_id END, \
           trashed_at = CASE WHEN ?5 IS NULL THEN trashed_at \
                             WHEN ?5 THEN COALESCE(trashed_at, ?6) ELSE NULL END, \
           updated_at = ?6 \
         WHERE id = ?7",
    )
    .bind(title)
    .bind(properties)
    .bind(blocks)
    .bind(detach)
    .bind(patch.trashed)
    .bind(now_iso())
    .bind(id)
    .execute(pool)
    .await?;
    get(pool, id).await
}

/// Deletes a page in Trash for good, with its children.
pub async fn delete_forever(pool: &SqlitePool, id: &str) -> Result<()> {
    get(pool, id).await?;
    // A child is in Trash when its parent is, even without its own trash time.
    if !in_trash(pool, id).await? {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "page_not_in_trash",
            message: "move the page to Trash before deleting it for good".into(),
        });
    }
    sqlx::query(
        "DELETE FROM office_pages WHERE id IN ( \
           WITH RECURSIVE sub(id) AS ( \
             SELECT ?1 UNION ALL SELECT p.id FROM office_pages p JOIN sub ON p.parent_id = sub.id \
           ) SELECT id FROM sub)",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Records the page's conversation with Main, created on the first question. When two first
/// questions race, the one recorded first wins; returns the conversation the page keeps.
pub async fn set_conversation(
    pool: &SqlitePool,
    id: &str,
    conversation_id: &str,
) -> Result<String> {
    sqlx::query(
        "UPDATE office_pages SET conversation_id = ?1 WHERE id = ?2 AND conversation_id IS NULL",
    )
    .bind(conversation_id)
    .bind(id)
    .execute(pool)
    .await?;
    let kept: Option<String> =
        sqlx::query_scalar("SELECT conversation_id FROM office_pages WHERE id = ?1")
            .bind(id)
            .fetch_one(pool)
            .await?;
    Ok(kept.unwrap_or_else(|| conversation_id.to_owned()))
}

/// One line naming the page; Main reads its content with `office_space`. A bot may have
/// written the title, so it never reaches the operator's turn: a bot's page is named by id only,
/// and the operator's title loses the characters that could close the line.
pub(crate) fn page_prompt(page: &Page, message: &str) -> String {
    let id = &page.summary.id;
    if let Some(bot) = &page.summary.created_by {
        return format!("[Office page: {id} | written by bot {bot}]\n\n{message}");
    }
    let title: String = page
        .summary
        .title
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '[' | ']' | '|'))
        .collect();
    let title = match title.trim() {
        "" => "Untitled",
        title => title,
    };
    format!("[Office page: {id} | Title: {title}]\n\n{message}")
}

pub(crate) async fn ask_about_office_page(
    runtime: &RuntimeState,
    operator_id: &str,
    id: &str,
    raw_message: &str,
    steering: Option<SteeringInput>,
) -> Result<Value> {
    let message = require_turn_message(raw_message)?;
    let pool = runtime.pool();
    // A page in Trash has no Dino panel and cannot be messaged or steered.
    if in_trash(pool.as_ref(), id).await? {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "page_in_trash",
            message: "restore the page from Trash before asking about it".into(),
        });
    }

    let mut page = get(pool.as_ref(), id).await?;
    if let Some(steering) = steering {
        let outcome = submit_or_steer_turn(
            runtime,
            operator_id,
            SpaceTurnInput {
                conversation_id: page.conversation_id.clone().unwrap_or_default(),
                message: message.to_owned(),
                prompt: String::new(),
                steering: Some(steering),
                skill_name: OFFICE_SKILL,
                mission_id: None,
                fenced_folder: None,
                memory_project_id: None,
            },
        )
        .await?;
        return Ok(json!({ "page": page, "run": outcome.run }));
    }

    runtime.engine()?;
    let conversation_id = match page.conversation_id.clone() {
        Some(existing) => existing,
        None => {
            let title = match page.summary.title.trim() {
                "" => "Untitled",
                title => title,
            };
            let conversation = ConversationManager::new(pool.clone())
                .create_owned_conversation(
                    LOCAL_CONVERSATION_OWNER_ID,
                    "session",
                    &format!("Office: {title}"),
                )
                .await?;
            let kept = set_conversation(pool.as_ref(), id, &conversation.id).await?;
            page.conversation_id = Some(kept.clone());
            kept
        }
    };

    let outcome = submit_or_steer_turn(
        runtime,
        operator_id,
        SpaceTurnInput {
            conversation_id,
            message: message.to_owned(),
            prompt: page_prompt(&page, message),
            steering: None,
            skill_name: OFFICE_SKILL,
            mission_id: None,
            fenced_folder: None,
            memory_project_id: None,
        },
    )
    .await?;
    Ok(json!({ "page": page, "run": outcome.run }))
}

#[cfg(test)]
#[path = "office_tests.rs"]
mod tests;
