//! Failure cases: deferred schemas are absent at turn start, exact and lexical
//! searches return the wrong tools, bad queries mutate state, limits are ignored,
//! discovered tools cannot execute, live disables or scopes leak, external tools
//! go stale, and discoveries leak across independent turns.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use async_trait::async_trait;
use rushdino_agent::tool_registry::{SessionToolContext, Tool, ToolRegistry};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

struct FakeTool {
    name: String,
    description: String,
    calls: Arc<AtomicUsize>,
}

impl FakeTool {
    fn shared(
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> (Arc<dyn Tool>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        (
            Arc::new(Self {
                name: name.into(),
                description: description.into(),
                calls: calls.clone(),
            }),
            calls,
        )
    }
}

#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"value": {"type": "string"}},
            "required": ["value"]
        })
    }

    async fn execute(&self, args: Value) -> rushdino_common::Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"executed": self.name, "arguments": args}).to_string())
    }
}

fn register(registry: &ToolRegistry, name: &str, description: &str) -> Arc<AtomicUsize> {
    let (tool, calls) = FakeTool::shared(name, description);
    registry.insert(tool);
    calls
}

fn definition_names(ctx: &SessionToolContext) -> Vec<String> {
    ctx.active_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect()
}

fn search_tool(registry: &ToolRegistry) -> Arc<dyn Tool> {
    registry.get("tool_search").expect("turn search tool")
}

fn parse_search_result(result: &str) -> Value {
    serde_json::from_str(result).expect("search result JSON")
}

#[tokio::test]
async fn tool_discovery_is_scoped_callable_and_turn_local() {
    let registry = Arc::new(ToolRegistry::new());
    register(&registry, "message", "Present a message to the user.");
    register(
        &registry,
        "request_user_input",
        "Ask the user for an input value.",
    );
    let memory_calls = register(
        &registry,
        "memory_search",
        "Search prior work, decisions, preferences, and todos.",
    );
    register(&registry, "memory_write", "Write a durable memory note.");
    register(&registry, "web_search", "Search public web pages.");
    for index in 0..12 {
        register(
            &registry,
            &format!("catalog_{index:02}"),
            &format!("Common capability result {index:02}."),
        );
    }

    let base = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());
    let (first_registry, first_ctx) = base.for_turn(&registry);
    let initial_names = definition_names(&first_ctx);
    let initial_definitions = first_ctx.active_definitions();
    let catalog_definitions = base.active_definitions();
    let mut legacy_definitions: Vec<_> = catalog_definitions
        .iter()
        .map(|tool| (&tool.name, &tool.description, &tool.parameters))
        .collect();
    legacy_definitions.sort_by(|a, b| a.0.cmp(b.0));
    let legacy_digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&legacy_definitions).unwrap())
    );
    assert_ne!(
        rushdino_agent::epoch::tool_digest(&catalog_definitions),
        legacy_digest
    );
    assert_eq!(
        initial_names,
        vec![
            "message".to_owned(),
            "request_user_input".to_owned(),
            "tool_search".to_owned()
        ]
    );
    assert!(first_registry.get("memory_search").is_some());

    let found = parse_search_result(
        &search_tool(&first_registry)
            .execute(json!({"query": "MEMORY_SEARCH"}))
            .await
            .unwrap(),
    );
    assert_eq!(found["tools"][0]["name"], "memory_search");
    let discovered = first_ctx
        .active_definitions()
        .into_iter()
        .find(|definition| definition.name == "memory_search")
        .expect("discovery activates its schema");
    assert_eq!(
        discovered.parameters,
        json!({
            "type": "object",
            "properties": {"value": {"type": "string"}},
            "required": ["value"]
        })
    );
    let execution = first_registry
        .get("memory_search")
        .expect("discovered tool remains callable")
        .execute(json!({"value": "decision"}))
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&execution).unwrap()["executed"],
        "memory_search"
    );
    assert_eq!(memory_calls.load(Ordering::SeqCst), 1);

    let lexical = parse_search_result(
        &search_tool(&first_registry)
            .execute(json!({"query": "prior work decisions"}))
            .await
            .unwrap(),
    );
    assert_eq!(lexical["tools"][0]["name"], "memory_search");

    registry.set_disabled(vec!["memory_search".to_owned()]);
    assert!(first_registry.get("memory_search").is_none());
    assert!(!definition_names(&first_ctx).contains(&"memory_search".to_owned()));
    let disabled_search = parse_search_result(
        &search_tool(&first_registry)
            .execute(json!({"query": "memory_search"}))
            .await
            .unwrap(),
    );
    assert_eq!(disabled_search["tools"], json!([]));
    assert_eq!(disabled_search["total_matches"], 0);
    registry.set_disabled(Vec::new());
    assert!(first_registry.get("memory_search").is_some());

    let missing = search_tool(&first_registry).execute(json!({})).await;
    let invalid = search_tool(&first_registry)
        .execute(json!({"query": "   "}))
        .await;
    let wrong_type = search_tool(&first_registry)
        .execute(json!({"query": 17}))
        .await;
    assert!(missing.is_err());
    assert!(invalid.is_err());
    assert!(wrong_type.is_err());
    for limit in [0, 11, -1] {
        assert!(search_tool(&first_registry)
            .execute(json!({"query": "memory", "limit": limit}))
            .await
            .is_err());
    }

    let no_match = parse_search_result(
        &search_tool(&first_registry)
            .execute(json!({"query": "zxqvnonexistent91"}))
            .await
            .unwrap(),
    );
    assert_eq!(no_match["tools"], json!([]));

    let default_limit_registry = base.for_turn(&registry).0;
    let default_limit = parse_search_result(
        &search_tool(&default_limit_registry)
            .execute(json!({"query": "common capability"}))
            .await
            .unwrap(),
    );
    assert_eq!(default_limit["tools"].as_array().unwrap().len(), 5);
    assert_eq!(default_limit["total_matches"], 12);

    let max_limit_registry = base.for_turn(&registry).0;
    let max_limit = parse_search_result(
        &search_tool(&max_limit_registry)
            .execute(json!({"query": "common capability", "limit": 10}))
            .await
            .unwrap(),
    );
    assert_eq!(max_limit["tools"].as_array().unwrap().len(), 10);

    let (fresh_registry, fresh_ctx) = base.for_turn(&registry);
    assert_eq!(definition_names(&fresh_ctx), initial_names);
    assert!(fresh_registry.get("memory_search").is_some());

    let (left_registry, left_ctx) = base.for_turn(&registry);
    let (right_registry, right_ctx) = base.for_turn(&registry);
    let left_search = search_tool(&left_registry);
    let right_search = search_tool(&right_registry);
    let (left, right) = tokio::join!(
        left_search.execute(json!({"query": "memory_search"})),
        right_search.execute(json!({"query": "web_search"})),
    );
    left.unwrap();
    right.unwrap();
    assert!(definition_names(&left_ctx).contains(&"memory_search".to_owned()));
    assert!(!definition_names(&left_ctx).contains(&"web_search".to_owned()));
    assert!(definition_names(&right_ctx).contains(&"web_search".to_owned()));
    assert!(!definition_names(&right_ctx).contains(&"memory_search".to_owned()));

    let scoped = SessionToolContext::scoped(
        base.pool_tools(),
        &["message", "request_user_input", "memory_search"],
    );
    let (scoped_registry, scoped_ctx) = scoped.for_turn(&registry);
    let outside = parse_search_result(
        &search_tool(&scoped_registry)
            .execute(json!({"query": "web_search"}))
            .await
            .unwrap(),
    );
    assert_eq!(outside["tools"], json!([]));
    assert!(scoped_registry.get("web_search").is_none());
    assert!(!definition_names(&scoped_ctx).contains(&"web_search".to_owned()));

    let external_context =
        SessionToolContext::with_external(base.pool_tools().to_vec(), registry.clone());
    let (external_tool, external_calls) =
        FakeTool::shared("mcp_notes", "Search notes from the connected MCP source.");
    let (hidden_tool, _) = FakeTool::shared("mcp_hidden", "Private disabled MCP tool.");
    registry.set_external("notes", vec![external_tool]);
    registry.set_external("private", vec![hidden_tool]);
    registry.set_disabled(vec!["mcp_hidden".to_owned()]);
    let (external_registry, external_ctx) = external_context.for_turn(&registry);
    assert!(definition_names(&external_ctx).contains(&"tool_search".to_owned()));
    assert!(!definition_names(&external_ctx).contains(&"mcp_notes".to_owned()));
    let external_search = parse_search_result(
        &search_tool(&external_registry)
            .execute(json!({"query": "MCP_NOTES"}))
            .await
            .unwrap(),
    );
    assert_eq!(external_search["tools"][0]["name"], "mcp_notes");
    assert!(definition_names(&external_ctx).contains(&"mcp_notes".to_owned()));
    external_registry
        .get("mcp_notes")
        .expect("current external tool is callable")
        .execute(json!({"value": "note"}))
        .await
        .unwrap();
    assert_eq!(external_calls.load(Ordering::SeqCst), 1);
    let hidden = parse_search_result(
        &search_tool(&external_registry)
            .execute(json!({"query": "mcp_hidden"}))
            .await
            .unwrap(),
    );
    assert_eq!(hidden["tools"], json!([]));
    assert!(external_registry.get("mcp_hidden").is_none());

    let disabled_registry = ToolRegistry::new();
    register(
        &disabled_registry,
        "message",
        "Present a message to the user.",
    );
    register(
        &disabled_registry,
        "request_user_input",
        "Ask the user for an input value.",
    );
    register(&disabled_registry, "memory_search", "Search prior work.");
    disabled_registry.set_disabled(vec!["message".to_owned()]);
    let disabled_base = SessionToolContext::new(disabled_registry.all_tools());
    let (disabled_turn, disabled_ctx) = disabled_base.for_turn(&disabled_registry);
    assert!(!definition_names(&disabled_ctx).contains(&"message".to_owned()));
    assert!(definition_names(&disabled_ctx).contains(&"request_user_input".to_owned()));
    assert!(disabled_turn.get("message").is_none());

    registry.set_disabled(vec!["tool_search".to_owned()]);
    let (search_disabled_registry, search_disabled_ctx) = base.for_turn(&registry);
    assert!(search_disabled_registry.get("tool_search").is_none());
    assert!(!definition_names(&search_disabled_ctx).contains(&"tool_search".to_owned()));
    registry.set_disabled(Vec::new());

    let artifact = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist/tool-discovery-smoke.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(
        artifact,
        serde_json::to_string_pretty(&json!({
            "initialTools": initial_names,
            "exactMatch": found["tools"][0]["name"],
            "lexicalMatch": lexical["tools"][0]["name"],
            "defaultLimit": default_limit["tools"].as_array().unwrap().len(),
            "maximumLimit": max_limit["tools"].as_array().unwrap().len(),
            "noMatchCount": no_match["tools"].as_array().unwrap().len(),
            "discoveredToolExecuted": memory_calls.load(Ordering::SeqCst),
            "externalToolExecuted": external_calls.load(Ordering::SeqCst),
            "scopedToolLeak": outside["tools"].as_array().unwrap().len(),
            "turnStateIndependent": true,
            "disabledBuiltinExcluded": true,
            "schemaDefinitionCounts": {
                "initial": initial_definitions.len(),
                "catalog": catalog_definitions.len()
            },
            "serializedSchemaBytes": {
                "initial": serde_json::to_vec(&initial_definitions).unwrap().len(),
                "catalog": serde_json::to_vec(&catalog_definitions).unwrap().len()
            }
        }))
        .unwrap(),
    )
    .unwrap();
}
