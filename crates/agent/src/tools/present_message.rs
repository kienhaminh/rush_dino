use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{
    panel::{
        source_hash, PanelAction, PanelBinding, PanelCount, PanelDocument, PanelEntityType,
        PanelRow, MAX_PANEL_BINDINGS, MAX_PANEL_ROWS, MAX_PANEL_SOURCE_BYTES, PANEL_LIBRARY_ID,
        PANEL_LIBRARY_VERSION, PANEL_VERSION,
    },
    rich_content::RichContentBlock,
    AppError, Result, RichContent,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};

use crate::{
    project_scope::{self, ProjectScope},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

const MESSAGE_RESULT_KIND: &str = "rushdino.message.presentation.v1";
const MAX_PROJECT_ID_BYTES: usize = 128;
const MESSAGE_DESCRIPTION: &str = concat!(
    "Attach formatted blocks to the final assistant message. For an optional interactive panel, add one block with type openui, source, and bindings. Use only the contracted literal component grammar. Bindings use projects, tasks, or workflows and may include projectId. The shared worker validates source grammar; the server supplies immutable rows and open actions. Panels are available only in local desktop/mobile user conversations.\n\n",
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/prompts/openui-prompt.txt"))
);

pub struct PresentMessageTool {
    pool: Option<Arc<SqlitePool>>,
}

impl PresentMessageTool {
    /// Creates a text-only presenter for tools that do not have a database.
    pub fn new() -> Self {
        Self { pool: None }
    }

    pub fn with_pool(pool: Arc<SqlitePool>) -> Self {
        Self { pool: Some(pool) }
    }
}

impl Default for PresentMessageTool {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenUiProposal {
    #[serde(rename = "type")]
    block_type: String,
    source: String,
    bindings: Vec<OpenUiBindingProposal>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenUiBindingProposal {
    name: String,
    kind: OpenUiBindingKind,
    project_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum OpenUiBindingKind {
    Projects,
    Tasks,
    Workflows,
}

impl OpenUiBindingKind {
    fn entity_type(&self) -> PanelEntityType {
        match self {
            Self::Projects => PanelEntityType::Project,
            Self::Tasks => PanelEntityType::Task,
            Self::Workflows => PanelEntityType::Workflow,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PresentMessageResult {
    kind: String,
    pub(crate) output: String,
    pub(crate) rich_content: RichContent,
}

impl PresentMessageResult {
    fn new(rich_content: RichContent) -> Self {
        let output = format!(
            "structured presentation accepted with {} blocks",
            rich_content.blocks.len()
        );
        Self::with_output(output, rich_content)
    }

    pub(crate) fn with_output(output: String, rich_content: RichContent) -> Self {
        Self {
            kind: MESSAGE_RESULT_KIND.to_owned(),
            output,
            rich_content,
        }
    }

    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self)
            .map_err(|error| AppError::Validation(format!("invalid message result: {error}")))
    }

    pub(crate) fn decode(output: &str) -> Result<Option<Self>> {
        let Ok(value) = serde_json::from_str::<Value>(output) else {
            return Ok(None);
        };
        if value.get("kind").and_then(Value::as_str) != Some(MESSAGE_RESULT_KIND) {
            return Ok(None);
        }
        let result: Self = serde_json::from_value(value)
            .map_err(|error| AppError::Validation(format!("invalid message result: {error}")))?;
        result.rich_content.validate()?;
        Ok(Some(result))
    }
}

struct AuthorizedScope {
    project_id: Option<String>,
    owner_id: String,
}

#[async_trait]
impl Tool for PresentMessageTool {
    fn name(&self) -> &str {
        "message"
    }

    fn description(&self) -> &str {
        MESSAGE_DESCRIPTION
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "fallbackText": {
                    "type": "string",
                    "description": "Required plain-text fallback that older clients can display. OpenUI fallback is generated from the same bounded rows as the panel."
                },
                "blocks": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "oneOf": [
                            {
                                "type": "object",
                                "properties": {
                                    "type": {
                                        "type": "string",
                                        "enum": ["formatted_text", "code_block", "link_list", "image", "link_buttons"]
                                    }
                                },
                                "required": ["type"]
                            },
                            {
                                "type": "object",
                                "additionalProperties": false,
                                "properties": {
                                    "type": {"type": "string", "enum": ["openui"]},
                                    "source": {
                                        "type": "string",
                                        "maxLength": MAX_PANEL_SOURCE_BYTES,
                                        "description": "Use one root assignment. Prefer a titled template, for example root = Panel([Text(\"Task overview\"), TaskOverview(\"tasks\")]); compose Metrics, DataTable, BarChart, and Checklist only when no template fits. Only nested literal component calls and arrays are supported."
                                    },
                                    "bindings": {
                                        "type": "array",
                                        "maxItems": MAX_PANEL_BINDINGS,
                                        "items": {
                                            "type": "object",
                                            "additionalProperties": false,
                                            "properties": {
                                                "name": {"type": "string", "maxLength": 32, "description": "ASCII identifier referenced by Metrics, DataTable, BarChart, or a template."},
                                                "kind": {"type": "string", "enum": ["projects", "tasks", "workflows"]},
                                                "projectId": {"type": "string", "maxLength": MAX_PROJECT_ID_BYTES, "description": "Optional in Main; Project-scoped runs are locked to their active Project."}
                                            },
                                            "required": ["name", "kind"]
                                        }
                                    }
                                },
                                "required": ["type", "source", "bindings"]
                            }
                        ]
                    }
                }
            },
            "required": ["fallbackText", "blocks"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        validate_root_fields(&args)?;
        let raw_blocks = args
            .get("blocks")
            .and_then(Value::as_array)
            .ok_or_else(|| AppError::Validation("blocks must be an array".to_owned()))?;
        let has_openui = raw_blocks
            .iter()
            .any(|block| block.get("type").and_then(Value::as_str) == Some("openui"));

        let rich_content = if has_openui {
            self.build_openui_content(&args, raw_blocks).await?
        } else {
            RichContent::from_tool_value(&args)?
        };
        rich_content.validate()?;
        PresentMessageResult::new(rich_content).encode()
    }
}

impl PresentMessageTool {
    async fn build_openui_content(
        &self,
        args: &Value,
        raw_blocks: &[Value],
    ) -> Result<RichContent> {
        if raw_blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("openui"))
            .count()
            > 1
        {
            return Err(AppError::Validation(
                "message supports at most one OpenUI panel".to_owned(),
            ));
        }
        let fallback_text = args
            .get("fallbackText")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| AppError::Validation("fallbackText is required".to_owned()))?;
        let proposal = raw_blocks
            .iter()
            .find(|block| block.get("type").and_then(Value::as_str) == Some("openui"))
            .cloned()
            .ok_or_else(|| AppError::Validation("missing OpenUI proposal".to_owned()))?;
        let proposal: OpenUiProposal = serde_json::from_value(proposal)
            .map_err(|error| AppError::Validation(format!("invalid OpenUI proposal: {error}")))?;
        if proposal.block_type != "openui" {
            return Err(AppError::Validation("invalid OpenUI block type".to_owned()));
        }
        if proposal.source.is_empty() || proposal.source.len() > MAX_PANEL_SOURCE_BYTES {
            return Err(AppError::Validation(format!(
                "OpenUI source must contain 1 to {MAX_PANEL_SOURCE_BYTES} bytes"
            )));
        }
        validate_bindings(&proposal.bindings)?;

        let pool = self
            .pool
            .as_ref()
            .ok_or_else(|| AppError::Validation("OpenUI snapshot data is unavailable".into()))?;
        let mut transaction = pool.begin().await?;
        let authorized = Self::authorize_scope(&mut transaction).await?;
        let panel = Self::resolve_panel(proposal, &authorized, &mut transaction).await?;
        transaction.commit().await?;
        let generated_fallback = panel.fallback_text.clone();

        let mut blocks = Vec::with_capacity(raw_blocks.len());
        for block in raw_blocks {
            if block.get("type").and_then(Value::as_str) == Some("openui") {
                blocks.push(RichContentBlock::Openui {
                    panel: panel.clone(),
                });
            } else {
                blocks.push(parse_legacy_block(block, fallback_text)?);
            }
        }
        let mut fallback_text = fallback_text.to_owned();
        fallback_text.push_str("\n\n");
        fallback_text.push_str(&generated_fallback);
        Ok(RichContent {
            fallback_text,
            blocks,
        })
    }

    async fn authorize_scope(tx: &mut Transaction<'_, Sqlite>) -> Result<AuthorizedScope> {
        let context = current_tool_execution_context().ok_or_else(|| {
            AppError::Validation("OpenUI requires an authorized conversation context".to_owned())
        })?;
        if context.actor_id != "main" || context.delegation_depth != 0 {
            return Err(AppError::Validation(
                "OpenUI panels are available only to Main".to_owned(),
            ));
        }
        let scope = project_scope::current().ok_or_else(|| {
            AppError::Validation("OpenUI requires an active ProjectScope".to_owned())
        })?;
        let conversation_id = context
            .conversation_id
            .filter(|conversation_id| !conversation_id.trim().is_empty())
            .ok_or_else(|| {
                AppError::Validation("OpenUI requires a user conversation".to_owned())
            })?;
        let owner_id: String =
            sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(|| AppError::Validation("OpenUI operator is unavailable".to_owned()))?;
        let conversation =
            sqlx::query("SELECT owner_id,kind,source,project_id FROM conversations WHERE id=?")
                .bind(conversation_id)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(|| {
                    AppError::Validation("OpenUI requires a user conversation".to_owned())
                })?;
        let conversation_owner_id: String = conversation.get("owner_id");
        let kind: String = conversation.get("kind");
        let source: String = conversation.get("source");
        let conversation_project_id: Option<String> = conversation.get("project_id");
        if conversation_owner_id != rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID
            || kind != "user"
            || !matches!(source.as_str(), "desktop" | "mobile")
        {
            return Err(AppError::Validation(
                "OpenUI panels are available only in local desktop/mobile user conversations"
                    .to_owned(),
            ));
        }
        let project_id = match (scope, conversation_project_id) {
            (ProjectScope::Main, None) => None,
            (ProjectScope::Project(active), Some(stored)) if active == stored => Some(active),
            _ => {
                return Err(AppError::Validation(
                    "OpenUI conversation does not match the active ProjectScope".to_owned(),
                ));
            }
        };
        if let Some(project_id) = &project_id {
            ensure_project_exists(tx, project_id).await?;
        }
        Ok(AuthorizedScope {
            project_id,
            owner_id,
        })
    }

    async fn resolve_panel(
        proposal: OpenUiProposal,
        authorized: &AuthorizedScope,
        tx: &mut Transaction<'_, Sqlite>,
    ) -> Result<PanelDocument> {
        let mut data_bindings = BTreeMap::new();
        let mut actions = Vec::new();
        let mut total_rows = 0;
        for binding_proposal in proposal.bindings {
            let entity_type = binding_proposal.kind.entity_type();
            let effective_project_id = effective_project_id(
                tx,
                authorized.project_id.as_deref(),
                binding_proposal.project_id.as_deref(),
            )
            .await?;
            let remaining = MAX_PANEL_ROWS - total_rows;
            let rows = if remaining == 0 {
                Vec::new()
            } else {
                fetch_rows(
                    tx,
                    &authorized.owner_id,
                    entity_type,
                    effective_project_id.as_deref(),
                    remaining,
                )
                .await?
            };
            total_rows += rows.len();
            let binding = PanelBinding {
                title: entity_type.title().to_owned(),
                entity_type,
                counts: panel_counts(&rows),
                rows,
            };
            for row in &binding.rows {
                actions.push(PanelAction {
                    id: format!("{}:{}", binding_proposal.name, row.id),
                    label: row.label.clone(),
                    entity_type: binding.entity_type,
                    entity_id: row.id.clone(),
                });
            }
            data_bindings.insert(binding_proposal.name, binding);
        }

        let mut panel = PanelDocument {
            version: PANEL_VERSION,
            library_id: PANEL_LIBRARY_ID.to_owned(),
            library_version: PANEL_LIBRARY_VERSION.to_owned(),
            panel_id: uuid::Uuid::new_v4().to_string(),
            source_hash: source_hash(&proposal.source),
            source: proposal.source,
            snapshot_at: Utc::now().to_rfc3339(),
            fallback_text: String::new(),
            scope_project_id: authorized.project_id.clone(),
            data_bindings,
            actions,
        };
        panel.fallback_text = panel_fallback(&panel);
        panel.validate()?;
        Ok(panel)
    }
}

fn validate_root_fields(args: &Value) -> Result<()> {
    let object = args
        .as_object()
        .ok_or_else(|| AppError::Validation("message arguments must be an object".to_owned()))?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "fallbackText" | "blocks"))
    {
        return Err(AppError::Validation(
            "message arguments may contain only fallbackText and blocks".to_owned(),
        ));
    }
    Ok(())
}

fn validate_bindings(bindings: &[OpenUiBindingProposal]) -> Result<()> {
    if bindings.len() > MAX_PANEL_BINDINGS {
        return Err(AppError::Validation(format!(
            "OpenUI supports at most {MAX_PANEL_BINDINGS} bindings"
        )));
    }
    let mut names = std::collections::HashSet::new();
    for binding in bindings {
        if !rushdino_common::panel::binding_name_is_valid(&binding.name)
            || !names.insert(binding.name.as_str())
        {
            return Err(AppError::Validation(
                "OpenUI binding names must be unique ASCII identifiers of at most 32 characters"
                    .to_owned(),
            ));
        }
        if let Some(project_id) = &binding.project_id {
            if project_id.trim().is_empty() || project_id.len() > MAX_PROJECT_ID_BYTES {
                return Err(AppError::Validation(
                    "projectId must contain 1 to 128 bytes".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

fn parse_legacy_block(value: &Value, fallback_text: &str) -> Result<RichContentBlock> {
    let rich_content = RichContent::from_tool_value(&json!({
        "fallbackText": fallback_text,
        "blocks": [value]
    }))?;
    rich_content
        .blocks
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Validation("message block is empty".to_owned()))
}

async fn ensure_project_exists(connection: &mut SqliteConnection, project_id: &str) -> Result<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
        .bind(project_id)
        .fetch_one(connection)
        .await?;
    if !exists {
        return Err(AppError::Validation(
            "OpenUI Project is unavailable".to_owned(),
        ));
    }
    Ok(())
}

async fn effective_project_id(
    connection: &mut SqliteConnection,
    active_project_id: Option<&str>,
    requested_project_id: Option<&str>,
) -> Result<Option<String>> {
    match active_project_id {
        Some(active) => {
            if requested_project_id.is_some_and(|requested| requested != active) {
                return Err(AppError::Validation(
                    "OpenUI bindings cannot leave the active Project".to_owned(),
                ));
            }
            Ok(Some(active.to_owned()))
        }
        None => {
            if let Some(requested) = requested_project_id {
                ensure_project_exists(connection, requested).await?;
                Ok(Some(requested.to_owned()))
            } else {
                Ok(None)
            }
        }
    }
}

async fn fetch_rows(
    connection: &mut SqliteConnection,
    owner_id: &str,
    entity_type: PanelEntityType,
    project_id: Option<&str>,
    limit: usize,
) -> Result<Vec<PanelRow>> {
    let limit = limit as i64;
    let rows = match entity_type {
        PanelEntityType::Project => {
            sqlx::query(
                "SELECT id,substr(name,1,512) AS label FROM projects \
                 WHERE (? IS NULL OR id=?) ORDER BY updated_at DESC,created_at DESC,id LIMIT ?",
            )
            .bind(project_id)
            .bind(project_id)
            .bind(limit)
            .fetch_all(&mut *connection)
            .await?
            .into_iter()
            .map(|row| PanelRow {
                id: row.get("id"),
                label: row.get("label"),
                status: "active".to_owned(),
            })
            .collect()
        }
        PanelEntityType::Task => {
            sqlx::query(
                "SELECT t.task_id AS id,substr(t.title,1,512) AS label,t.state AS status \
                 FROM tasks t JOIN projects p ON p.id=t.project_id \
                 WHERE t.owner_id=? AND t.deleted_at IS NULL AND COALESCE(t.reason,'') <> 'deleted' \
                   AND (? IS NULL OR t.project_id=?) \
                 ORDER BY t.updated_at DESC,t.task_id LIMIT ?",
            )
            .bind(owner_id)
            .bind(project_id)
            .bind(project_id)
            .bind(limit)
            .fetch_all(&mut *connection)
            .await?
            .into_iter()
            .map(|row| PanelRow {
                id: row.get("id"),
                label: row.get("label"),
                status: row.get("status"),
            })
            .collect()
        }
        PanelEntityType::Workflow => {
            sqlx::query(
                "SELECT w.work_id AS id,substr(COALESCE(NULLIF(w.objective,''),w.request),1,512) AS label,w.state AS status \
                 FROM works w WHERE w.owner_id=? AND w.reason <> 'deleted' \
                 AND EXISTS(SELECT 1 FROM project_workflows pw JOIN projects p ON p.id=pw.project_id \
                   WHERE pw.work_id=w.work_id AND (? IS NULL OR pw.project_id=?)) \
                 ORDER BY w.updated_at DESC,w.work_id LIMIT ?",
            )
            .bind(owner_id)
            .bind(project_id)
            .bind(project_id)
            .bind(limit)
            .fetch_all(&mut *connection)
            .await?
            .into_iter()
            .map(|row| PanelRow {
                id: row.get("id"),
                label: row.get("label"),
                status: row.get("status"),
            })
            .collect()
        }
    };
    Ok(rows)
}

fn panel_counts(rows: &[PanelRow]) -> Vec<PanelCount> {
    let mut counts = BTreeMap::<&str, usize>::new();
    for row in rows {
        *counts.entry(&row.status).or_default() += 1;
    }
    if counts.is_empty() {
        return vec![PanelCount {
            label: "No items".to_owned(),
            value: 0,
        }];
    }
    counts
        .into_iter()
        .map(|(label, value)| PanelCount {
            label: label.to_owned(),
            value,
        })
        .collect()
}

fn panel_fallback(panel: &PanelDocument) -> String {
    if panel.data_bindings.is_empty() {
        return "Interactive panel with no data bindings.".to_owned();
    }
    let mut lines = Vec::new();
    for binding in panel.data_bindings.values() {
        for count in &binding.counts {
            lines.push(format!("{} shown: {}", count.label, count.value));
        }
        for row in &binding.rows {
            lines.push(format!("- {} ({})", row.label, row.status));
        }
        if binding.rows.is_empty() && binding.counts.is_empty() {
            lines.push(format!("{}: no rows", binding.title));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
#[path = "present_message_tests.rs"]
mod tests;
