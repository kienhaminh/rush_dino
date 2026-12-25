//! Tool dispatch binds a catalog declaration to typed Rust arguments and outputs.
//! Tests compare the declared input schema with the shape derived by `schemars`.

use std::{
    any::TypeId,
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{OnceLock, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};

use rushdino_common::{AppError, Result};

/// Explicit execution context handed to every tool invocation without relying on `task_local!`.
pub type ToolContext = crate::runtime_context::ToolExecutionContext;

/// Where a tool executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionTarget {
    Cloud,
    Client { client_id: String },
}

/// Origin of a tool inside the registry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ToolSource {
    BuiltIn,
    ServerCore,
    Mcp(String),
    Client(String),
}

impl ToolSource {
    pub fn is_external(&self) -> bool {
        matches!(self, Self::Mcp(_))
    }

    pub fn is_client(&self) -> bool {
        matches!(self, Self::Client(_))
    }

    pub fn is_dynamic(&self) -> bool {
        matches!(self, Self::Mcp(_) | Self::Client(_))
    }

    pub fn is_core(&self) -> bool {
        matches!(self, Self::BuiltIn | Self::ServerCore)
    }

    pub fn execution_target(&self) -> ExecutionTarget {
        match self {
            Self::Client(client_id) => ExecutionTarget::Client {
                client_id: client_id.clone(),
            },
            Self::BuiltIn | Self::ServerCore | Self::Mcp(_) => ExecutionTarget::Cloud,
        }
    }

    pub fn source_label(&self) -> &'static str {
        match self {
            Self::Client(_) => "client",
            Self::Mcp(_) => "external",
            Self::BuiltIn | Self::ServerCore => "core",
        }
    }
}

/// Stable UI & capability grouping shared by runtime metadata and API views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCategory {
    Files,
    Runtime,
    Web,
    Agents,
    Skills,
    Messaging,
    Registered,
}

impl ToolCategory {
    /// Ordered sections shared with the Desktop UI and agent roster views.
    pub const ALL_SECTIONS: [Self; 7] = [
        Self::Files,
        Self::Runtime,
        Self::Web,
        Self::Agents,
        Self::Skills,
        Self::Messaging,
        Self::Registered,
    ];

    pub fn section_id(self) -> &'static str {
        match self {
            Self::Files => "fs",
            Self::Runtime => "runtime",
            Self::Web => "web",
            Self::Agents => "agents",
            Self::Skills => "skills",
            Self::Messaging => "messaging",
            Self::Registered => "registered",
        }
    }

    pub fn section_label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Runtime => "Runtime",
            Self::Web => "Web",
            Self::Agents => "Agents",
            Self::Skills => "Skills",
            Self::Messaging => "Messaging",
            Self::Registered => "Registered",
        }
    }
}

/// Declarative metadata advertised by every registered tool.
#[derive(Debug, Clone)]
pub struct ToolMetadata {
    pub name: Cow<'static, str>,
    pub category: ToolCategory,
    pub source: ToolSource,
    pub max_calls_per_turn: Option<usize>,
    pub concurrency_safe: bool,
    pub timeout: Option<Duration>,
}

impl ToolMetadata {
    pub fn builtin(name: impl Into<Cow<'static, str>>, category: ToolCategory) -> Self {
        Self {
            name: name.into(),
            category,
            source: ToolSource::BuiltIn,
            max_calls_per_turn: None,
            concurrency_safe: false,
            timeout: None,
        }
    }

    pub fn server_core(name: impl Into<Cow<'static, str>>, category: ToolCategory) -> Self {
        Self {
            name: name.into(),
            category,
            source: ToolSource::ServerCore,
            max_calls_per_turn: None,
            concurrency_safe: false,
            timeout: None,
        }
    }

    pub fn mcp(server: impl Into<String>, name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            name: name.into(),
            category: ToolCategory::Registered,
            source: ToolSource::Mcp(server.into()),
            max_calls_per_turn: None,
            concurrency_safe: false,
            timeout: Some(Duration::from_secs(60)),
        }
    }

    pub fn client(
        client_id: impl Into<String>,
        name: impl Into<Cow<'static, str>>,
        category: ToolCategory,
    ) -> Self {
        Self {
            name: name.into(),
            category,
            source: ToolSource::Client(client_id.into()),
            max_calls_per_turn: None,
            concurrency_safe: false,
            timeout: Some(Duration::from_secs(60)),
        }
    }

    pub fn with_concurrency_safe(mut self, safe: bool) -> Self {
        self.concurrency_safe = safe;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn with_max_calls_per_turn(mut self, max_calls: usize) -> Self {
        self.max_calls_per_turn = Some(max_calls);
        self
    }
}

/// Complete invocation envelope handed from `ToolRouter` to `ToolOrchestrator`.
#[derive(Debug, Clone)]
pub struct ToolInvocation {
    pub call_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub context: ToolContext,
}

/// Data and effects reachable by this specific call. Conversation-scoped handlers enforce
/// their own resource binding, e.g. the current Telegram destination or a public URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionScope {
    /// Restricted to public data or to the current chat, including a paired DM.
    PublicOrCurrentChat,
    /// Confined by the external channel's execution context (seat, channel or turn workspace).
    Conversation,
    Workspace,
}

/// Object-safe tool contract held in [`crate::tool_registry::ToolRegistry`].
#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters(&self) -> Value;

    /// How and when to use this tool, for the system prompt of a turn that has it. A tool brings
    /// its own guide, so the prompt builder never names a tool.
    fn prompt_guide(&self) -> Option<&str> {
        None
    }

    /// Whether a turn with this context offers the tool to the model, so a tool that only works
    /// in some turns (a channel turn, Main with the operator) stays out of the others. The tool
    /// still checks its own authority when called.
    fn offered(&self, _ctx: &ToolContext) -> bool {
        true
    }

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::Workspace
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata {
            name: Cow::Owned(self.name().to_owned()),
            category: ToolCategory::Registered,
            source: ToolSource::BuiltIn,
            max_calls_per_turn: self.max_calls_per_turn(),
            concurrency_safe: self.concurrency_safe(),
            timeout: self.timeout(),
        }
    }

    /// Whether this call's result is written outside the workspace: web pages, search results,
    /// connector data, messages from outside chats. The server marks such a result as data,
    /// not instructions, before the model reads it, and remembers that the run read it.
    fn returns_outside_content(&self, _args: &Value) -> bool {
        self.metadata().source.is_external()
    }

    /// The part of this call that goes to people other than the operator (a post into a shared
    /// chat, an email, a calendar invite), for the grounding check in
    /// [`crate::safety::grounding`]. `None` when the call sends nothing to anyone else.
    fn outbound_text(&self, _ctx: &ToolContext, _args: &Value) -> Option<String> {
        None
    }

    /// Maximum number of times this tool may be called within a single react
    /// loop (one user turn). `None` means unlimited.
    fn max_calls_per_turn(&self) -> Option<usize> {
        None
    }

    /// Only reads, so it may run alongside other such calls from the same
    /// response; any other call runs alone, in the order the model made it.
    fn concurrency_safe(&self) -> bool {
        false
    }

    /// Invocation-aware concurrency safety check. Multi-action tools override this to
    /// allow read-only actions to run concurrently with other read-only tools.
    fn concurrency_safe_for_args(&self, _args: &Value) -> bool {
        self.concurrency_safe()
    }

    /// Whether this invocation is permitted inside a read-only subagent (`read_only: true`).
    fn allows_in_read_only_subagent(&self, _args: &Value) -> bool {
        crate::engine::subagents::READ_ONLY_TOOLS.contains(&self.name())
    }

    /// Whether this invocation mutates state, publishes, or starts asynchronous work that
    /// must be blocked while a routine result is provisional.
    fn blocks_provisional_routine(&self, _args: &Value) -> bool {
        false
    }

    /// Whether this invocation polls the status of an ongoing job so `RepeatGuard` applies
    /// the more generous status-poll ceiling and alternating-cycle exemption.
    fn is_status_poll(&self, _args: &Value) -> bool {
        false
    }

    /// Longest one call may run before it fails as `timeout`; `None` lets it
    /// run until it returns.
    fn timeout(&self) -> Option<Duration> {
        None
    }

    /// Executes with an explicit [`ToolContext`].
    async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String>;

    /// Convenience entry point using `ToolContext::default()`.
    async fn execute(&self, args: Value) -> Result<String> {
        self.execute_with_context(&ToolContext::default(), args)
            .await
    }
}

/// Conversion for typed tool outputs into wire text returned to providers.
pub trait IntoToolOutput: Send {
    fn into_tool_output(self, tool_name: &str) -> Result<String>;
}

impl IntoToolOutput for String {
    fn into_tool_output(self, _tool_name: &str) -> Result<String> {
        Ok(self)
    }
}

impl IntoToolOutput for Value {
    fn into_tool_output(self, tool_name: &str) -> Result<String> {
        serde_json::to_string_pretty(&self).map_err(|err| {
            AppError::Agent(format!(
                "failed to serialize output for `{tool_name}`: {err}"
            ))
        })
    }
}

/// Wrapper for any `Serialize` return value that should be pretty-printed as JSON.
pub struct JsonOutput<T>(pub T);

impl<T: Serialize + Send> IntoToolOutput for JsonOutput<T> {
    fn into_tool_output(self, tool_name: &str) -> Result<String> {
        serde_json::to_string_pretty(&self.0).map_err(|err| {
            AppError::Agent(format!(
                "failed to serialize output for `{tool_name}`: {err}"
            ))
        })
    }
}

/// YAML defines the model contract. Rust owns argument decoding and execution.
#[async_trait]
pub trait TypedTool: Send + Sync {
    type Args: DeserializeOwned + JsonSchema + Send + 'static;
    type Output: IntoToolOutput;

    const SPEC: &'static crate::tool_catalog::ToolSpec;
    fn metadata(&self) -> ToolMetadata;

    /// See [`Tool::prompt_guide`].
    fn prompt_guide(&self) -> Option<&str> {
        None
    }

    /// See [`Tool::offered`].
    fn offered(&self, _ctx: &ToolContext) -> bool {
        true
    }

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::Workspace
    }

    fn concurrency_safe_for_args(&self, _args: &Value) -> bool {
        self.metadata().concurrency_safe
    }

    /// See [`Tool::allows_in_read_only_subagent`].
    fn allows_in_read_only_subagent(&self, _args: &Value) -> bool {
        crate::engine::subagents::READ_ONLY_TOOLS.contains(&Self::SPEC.name)
    }

    /// See [`Tool::blocks_provisional_routine`].
    fn blocks_provisional_routine(&self, _args: &Value) -> bool {
        false
    }

    /// See [`Tool::is_status_poll`].
    fn is_status_poll(&self, _args: &Value) -> bool {
        false
    }

    /// See [`Tool::returns_outside_content`].
    fn returns_outside_content(&self, _args: &Value) -> bool {
        self.metadata().source.is_external()
    }

    /// See [`Tool::outbound_text`].
    fn outbound_text(&self, _ctx: &ToolContext, _args: &Value) -> Option<String> {
        None
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output>;
}

#[async_trait]
impl<T: TypedTool> Tool for T {
    fn name(&self) -> &str {
        T::SPEC.name
    }

    fn description(&self) -> &str {
        T::SPEC.description
    }

    fn parameters(&self) -> Value {
        T::SPEC.parameters.clone()
    }

    fn prompt_guide(&self) -> Option<&str> {
        TypedTool::prompt_guide(self)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        TypedTool::offered(self, ctx)
    }

    fn metadata(&self) -> ToolMetadata {
        TypedTool::metadata(self)
    }

    fn action_scope(&self, args: &Value) -> ActionScope {
        TypedTool::action_scope(self, args)
    }

    fn returns_outside_content(&self, args: &Value) -> bool {
        TypedTool::returns_outside_content(self, args)
    }

    fn outbound_text(&self, ctx: &ToolContext, args: &Value) -> Option<String> {
        TypedTool::outbound_text(self, ctx, args)
    }

    fn max_calls_per_turn(&self) -> Option<usize> {
        TypedTool::metadata(self).max_calls_per_turn
    }

    fn concurrency_safe(&self) -> bool {
        TypedTool::metadata(self).concurrency_safe
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        TypedTool::concurrency_safe_for_args(self, args)
    }

    fn allows_in_read_only_subagent(&self, args: &Value) -> bool {
        TypedTool::allows_in_read_only_subagent(self, args)
    }

    fn blocks_provisional_routine(&self, args: &Value) -> bool {
        TypedTool::blocks_provisional_routine(self, args)
    }

    fn is_status_poll(&self, args: &Value) -> bool {
        TypedTool::is_status_poll(self, args)
    }

    fn timeout(&self) -> Option<Duration> {
        TypedTool::metadata(self).timeout
    }

    async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String> {
        let name = T::SPEC.name;
        let parsed: T::Args = serde_json::from_value(args).map_err(|err| {
            AppError::Validation(format!("invalid arguments for `{name}`: {err}"))
        })?;
        let output = self.call(ctx, parsed).await?;
        output.into_tool_output(name)
    }
}

/// Generates and normalizes a provider-ready JSON Schema for `T`, memoized per type.
pub fn schema_for_type<T: JsonSchema + 'static>() -> Value {
    static SCHEMA_CACHE: OnceLock<RwLock<HashMap<TypeId, Value>>> = OnceLock::new();
    let cache = SCHEMA_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let id = TypeId::of::<T>();
    if let Some(cached) = cache.read().unwrap_or_else(|e| e.into_inner()).get(&id) {
        return cached.clone();
    }
    let root = schemars::schema_for!(T);
    let raw =
        serde_json::to_value(root).unwrap_or_else(|_| serde_json::json!({ "type": "object" }));
    let normalized = normalize_tool_schema(raw);
    cache
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, normalized.clone());
    normalized
}

/// Normalizes a `schemars`-generated schema for OpenAI strict mode, Anthropic, and Gemini:
/// - Inlines local `$ref` references from `$defs`/`definitions`
/// - Strips `$schema`, `$defs`, `definitions`, and root `title`
/// - Sets `additionalProperties: false` on object nodes with declared `properties` when unset
pub fn normalize_tool_schema(mut raw: Value) -> Value {
    let defs = extract_defs(&raw);
    let mut active_refs = HashSet::new();
    let mut normalized = resolve_node(raw.take(), &defs, &mut active_refs);
    if let Some(obj) = normalized.as_object_mut() {
        obj.remove("$schema");
        obj.remove("$defs");
        obj.remove("definitions");
        obj.remove("title");
    }
    normalized
}

fn extract_defs(raw: &Value) -> Map<String, Value> {
    let mut defs = Map::new();
    for key in ["$defs", "definitions"] {
        if let Some(Value::Object(map)) = raw.get(key) {
            for (k, v) in map {
                defs.insert(k.clone(), v.clone());
            }
        }
    }
    defs
}

fn resolve_node(
    node: Value,
    defs: &Map<String, Value>,
    active_refs: &mut HashSet<String>,
) -> Value {
    if let Some(ref_str) = node.get("$ref").and_then(Value::as_str).map(str::to_owned) {
        let def_name = ref_str
            .strip_prefix("#/$defs/")
            .or_else(|| ref_str.strip_prefix("#/definitions/"));
        if let Some(name) = def_name {
            if let Some(target) = defs.get(name) {
                if active_refs.insert(name.to_owned()) {
                    let mut merged = resolve_node(target.clone(), defs, active_refs);
                    if let (Some(merged_obj), Some(orig_obj)) =
                        (merged.as_object_mut(), node.as_object())
                    {
                        for (k, v) in orig_obj {
                            if k != "$ref" {
                                merged_obj.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    active_refs.remove(name);
                    return merged;
                }
            }
        }
    }

    match node {
        Value::Object(mut map) => {
            map.remove("$schema");
            map.remove("$defs");
            map.remove("definitions");
            for val in map.values_mut() {
                let taken = val.take();
                *val = resolve_node(taken, defs, active_refs);
            }
            let is_object = map
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t == "object");
            let has_properties = map.get("properties").is_some_and(Value::is_object);
            if is_object && has_properties && !map.contains_key("additionalProperties") {
                map.insert("additionalProperties".to_owned(), Value::Bool(false));
            }
            Value::Object(map)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| resolve_node(item, defs, active_refs))
                .collect(),
        ),
        other => other,
    }
}

/// A tool's structured result in the tools' one output style, every object key in snake_case.
/// For results built from records the HTTP API serializes in camelCase. Use it only where every
/// key is a field name, never where keys are data (such as answers keyed by a field the bot named).
pub fn snake_case_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (snake_case(&key), snake_case_keys(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(snake_case_keys).collect()),
        other => other,
    }
}

fn snake_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    let mut prev_lower = false;
    for ch in key.chars() {
        if ch.is_ascii_uppercase() {
            if prev_lower {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_lower = false;
        } else {
            out.push(ch);
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use schemars::JsonSchema;
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, Deserialize, JsonSchema)]
    struct EmptyArgs {}

    #[derive(Debug, Deserialize, JsonSchema)]
    #[serde(rename_all = "snake_case")]
    enum ActionKind {
        List,
        Get,
    }

    #[derive(Debug, Deserialize, JsonSchema)]
    struct SampleArgs {
        /// What operation to run.
        action: ActionKind,
        /// Optional identifier.
        id: Option<String>,
        /// Flexible metric values.
        metrics: Option<BTreeMap<String, Option<f64>>>,
    }

    struct EchoTool;

    #[derive(Serialize)]
    struct EchoOut {
        ok: bool,
    }

    #[async_trait]
    impl TypedTool for EchoTool {
        type Args = SampleArgs;
        type Output = JsonOutput<EchoOut>;

        const SPEC: &'static crate::tool_catalog::ToolSpec = {
            static ECHO: crate::tool_catalog::ToolSpec = crate::tool_catalog::ToolSpec {
                name: "echo",
                description: "Echo test",
                parameters: std::sync::LazyLock::new(schema_for_type::<SampleArgs>),
            };
            &ECHO
        };

        fn metadata(&self) -> ToolMetadata {
            ToolMetadata::builtin("echo", ToolCategory::Registered).with_concurrency_safe(true)
        }

        async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
            let _ = (args.action, args.id, args.metrics);
            Ok(JsonOutput(EchoOut { ok: true }))
        }
    }

    #[test]
    fn normalizes_empty_and_nested_schemars_output() {
        let empty = schema_for_type::<EmptyArgs>();
        assert_eq!(empty["type"], "object");
        assert!(empty.get("$schema").is_none());

        let schema = schema_for_type::<SampleArgs>();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], Value::Bool(false));
        assert!(schema.get("$defs").is_none());
        let action = &schema["properties"]["action"];
        assert_eq!(action["description"], "What operation to run.");
        assert_eq!(action["enum"], serde_json::json!(["list", "get"]));
    }

    #[tokio::test]
    async fn typed_tool_deserializes_validates_and_serializes() {
        let tool = EchoTool;
        let ctx = ToolContext {
            actor_id: "main".to_owned(),
            ..Default::default()
        };
        let out = tool
            .execute_with_context(&ctx, serde_json::json!({ "action": "list" }))
            .await
            .unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed, serde_json::json!({ "ok": true }));

        let err = tool
            .execute_with_context(&ctx, serde_json::json!({ "action": "bogus" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid arguments"), "{err}");
    }

    #[test]
    fn results_from_camel_case_records_read_in_snake_case() {
        let value = serde_json::json!({
            "task": {"assignedAgent": "dev", "labels": ["build:Ab"], "createdBy": "main"},
            "possibleOverlaps": [{"lastMessageId": "m1"}],
            "contentType": "text/html",
            "already_snake": 1,
            "runURL": "x"
        });
        assert_eq!(
            super::snake_case_keys(value),
            serde_json::json!({
                "task": {"assigned_agent": "dev", "labels": ["build:Ab"], "created_by": "main"},
                "possible_overlaps": [{"last_message_id": "m1"}],
                "content_type": "text/html",
                "already_snake": 1,
                "run_url": "x"
            })
        );
    }
}
