use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use rushdino_agent::tool_registry::Tool;
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{Column, Row, TypeInfo, ValueRef};

use crate::{
    Space, SpaceMigration, SpaceReader, SpaceScreenSpec, SpaceSkillSpec, SpaceTeammateSpec,
};

pub(super) const MANIFEST_FILE: &str = "space.toml";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceManifest {
    pub id: String,
    #[serde(default)]
    pub version: Option<String>,
    pub description: String,
    #[serde(default)]
    pub queries: Vec<SpaceQuerySpec>,
    #[serde(default)]
    pub screens: Vec<SpaceScreenSpec>,
    #[serde(default)]
    pub bots: Vec<SpaceBotManifest>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceBotManifest {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub description: String,
    pub system_prompt: String,
    #[serde(default)]
    pub rules: Option<String>,
    #[serde(default)]
    pub lead: bool,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub tools: Option<String>,
    #[serde(default)]
    pub skills: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub model_tier: Option<String>,
    #[serde(default = "default_bot_inbox_enabled")]
    pub inbox_enabled: bool,
    #[serde(default)]
    pub claim_tags: Option<String>,
    #[serde(default)]
    pub temperament: Option<String>,
    #[serde(default)]
    pub owns: Option<String>,
    #[serde(default)]
    pub anti_jobs: Option<String>,
    #[serde(default)]
    pub proof_requirements: Option<String>,
}

fn default_bot_inbox_enabled() -> bool {
    true
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

impl SpaceBotManifest {
    pub(super) fn into_spec(self) -> SpaceTeammateSpec {
        SpaceTeammateSpec {
            name: self.name.trim().to_owned(),
            display_name: clean_opt(self.display_name),
            description: self.description.trim().to_owned(),
            system_prompt: self.system_prompt.trim().to_owned(),
            rules: clean_opt(self.rules),
            lead: self.lead,
            icon: clean_opt(self.icon),
            tools: clean_opt(self.tools),
            skills: clean_opt(self.skills),
            color: clean_opt(self.color),
            model_tier: clean_opt(self.model_tier),
            inbox_enabled: self.inbox_enabled,
            claim_tags: clean_opt(self.claim_tags),
            temperament: clean_opt(self.temperament),
            owns: clean_opt(self.owns),
            anti_jobs: clean_opt(self.anti_jobs),
            oversight: None,
            proof_requirements: clean_opt(self.proof_requirements),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceQuerySpec {
    pub name: String,
    pub description: String,
    pub sql: String,
    #[serde(default)]
    pub params: Vec<SpaceQueryParamSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceQueryParamSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_param_kind")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
}

fn default_param_kind() -> String {
    "string".to_owned()
}

pub struct FolderSpace {
    pub(super) id: String,
    pub(super) version: Option<String>,
    pub(super) description: String,
    pub(super) migrations: Vec<SpaceMigration>,
    pub(super) queries: Vec<SpaceQuerySpec>,
    pub(super) bots: Vec<SpaceTeammateSpec>,
    pub(super) skills: Vec<SpaceSkillSpec>,
    pub(super) screens: Vec<SpaceScreenSpec>,
    pub(super) root: PathBuf,
}

impl FolderSpace {
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Space for FolderSpace {
    fn id(&self) -> &str {
        &self.id
    }

    fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn migrations(&self) -> &[SpaceMigration] {
        &self.migrations
    }

    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
        self.queries
            .iter()
            .cloned()
            .map(|spec| {
                Arc::new(FolderQueryTool {
                    spec,
                    reader: reader.clone(),
                }) as Arc<dyn Tool>
            })
            .collect()
    }

    fn starter_bots(&self) -> Vec<SpaceTeammateSpec> {
        self.bots.clone()
    }

    fn skills(&self) -> Vec<SpaceSkillSpec> {
        self.skills.clone()
    }

    fn screens(&self) -> Vec<SpaceScreenSpec> {
        self.screens.clone()
    }
}

struct FolderQueryTool {
    spec: SpaceQuerySpec,
    reader: SpaceReader,
}

#[async_trait]
impl Tool for FolderQueryTool {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn description(&self) -> &str {
        &self.spec.description
    }

    fn parameters(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for param in &self.spec.params {
            properties.insert(
                param.name.clone(),
                json!({
                    "type": json_schema_type(&param.kind),
                    "description": param.description,
                }),
            );
            if param.required {
                required.push(Value::String(param.name.clone()));
            }
        }
        let mut schema = Map::new();
        schema.insert("type".to_owned(), json!("object"));
        schema.insert("properties".to_owned(), Value::Object(properties));
        if !required.is_empty() {
            schema.insert("required".to_owned(), Value::Array(required));
        }
        Value::Object(schema)
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let obj = match &args {
            Value::Null => None,
            Value::Object(map) => Some(map),
            _ => {
                return Err(AppError::Validation(format!(
                    "tool {} expects an object of arguments",
                    self.spec.name
                )))
            }
        };

        let mut query = sqlx::query(&self.spec.sql);
        for param in &self.spec.params {
            let value = obj.and_then(|map| map.get(&param.name));
            if param.required && matches!(value, None | Some(Value::Null)) {
                return Err(AppError::Validation(format!(
                    "tool {} requires parameter `{}`",
                    self.spec.name, param.name
                )));
            }
            query = bind_json_param(query, &param.kind, value, &param.name)?;
        }

        let rows = query.fetch_all(self.reader.pool()).await?;
        let json_rows: Vec<Value> = rows.iter().map(sqlite_row_to_json).collect();
        Ok(serde_json::to_string(&json!({ "rows": json_rows }))
            .map_err(|err| AppError::Validation(format!("failed to encode query rows: {err}")))?)
    }
}

fn json_schema_type(kind: &str) -> &'static str {
    match kind {
        "integer" => "integer",
        "number" => "number",
        "boolean" => "boolean",
        _ => "string",
    }
}

fn bind_json_param<'q>(
    query: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    kind: &str,
    value: Option<&Value>,
    param_name: &str,
) -> Result<sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>> {
    let Some(value) = value else {
        return Ok(query.bind(Option::<String>::None));
    };
    if value.is_null() {
        return Ok(query.bind(Option::<String>::None));
    }
    match kind {
        "string" => match value.as_str() {
            Some(s) => Ok(query.bind(s.to_owned())),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be a string"
            ))),
        },
        "integer" => match value.as_i64() {
            Some(i) => Ok(query.bind(i)),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be an integer"
            ))),
        },
        "number" => match value.as_f64() {
            Some(n) => Ok(query.bind(n)),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be a number"
            ))),
        },
        "boolean" => match value.as_bool() {
            Some(b) => Ok(query.bind(b)),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be a boolean"
            ))),
        },
        other => Err(AppError::Validation(format!(
            "unsupported parameter kind {other:?}"
        ))),
    }
}

fn sqlite_row_to_json(row: &sqlx::sqlite::SqliteRow) -> Value {
    let mut obj = Map::new();
    for (idx, col) in row.columns().iter().enumerate() {
        let name = col.name().to_owned();
        let value = match row.try_get_raw(idx) {
            Ok(raw) if raw.is_null() => Value::Null,
            Ok(raw) => match raw.type_info().name() {
                "INTEGER" | "INT" | "BIGINT" | "SMALLINT" | "TINYINT" => row
                    .try_get::<i64, _>(idx)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null),
                "REAL" | "FLOAT" | "DOUBLE" => row
                    .try_get::<f64, _>(idx)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null),
                "BOOLEAN" => row
                    .try_get::<bool, _>(idx)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null),
                "BLOB" => row
                    .try_get::<Vec<u8>, _>(idx)
                    .map(|bytes| {
                        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                        Value::String(hex)
                    })
                    .unwrap_or(Value::Null),
                _ => row
                    .try_get::<String, _>(idx)
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            },
            Err(_) => Value::Null,
        };
        obj.insert(name, value);
    }
    Value::Object(obj)
}

pub(super) fn validate_read_only_sql(sql: &str, name: &str) -> Result<()> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(format!(
            "query `{name}` SQL cannot be empty"
        )));
    }
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed).trim();
    if body.contains(';') {
        return Err(AppError::Validation(format!(
            "query `{name}` SQL must contain a single read-only statement"
        )));
    }
    let upper = body.to_ascii_uppercase();
    if !(upper.starts_with("SELECT") || upper.starts_with("WITH")) {
        return Err(AppError::Validation(format!(
            "query `{name}` SQL must start with SELECT or WITH"
        )));
    }
    Ok(())
}
