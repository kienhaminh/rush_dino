use std::{collections::BTreeSet, fmt::Write, sync::OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Observation,
    ProjectModification,
    ProcessExecution,
    ExternalAction,
    OrchestrationMutation,
    Administration,
}

impl Effect {
    pub fn label(self) -> &'static str {
        match self {
            Self::Observation => "observation",
            Self::ProjectModification => "project_modification",
            Self::ProcessExecution => "process_execution",
            Self::ExternalAction => "external_action",
            Self::OrchestrationMutation => "orchestration_mutation",
            Self::Administration => "administration",
        }
    }
}

/// Whether a contract is delivered or only documented for planning.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Declared {
    Delivered,
    Reserved,
}

/// Who may see a contract at all.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    Task,
    Operator,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceSelector {
    pub resource: String,
    pub selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ErrorDoc {
    pub code: String,
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Example {
    pub description: String,
    pub arguments: Value,
    #[serde(default)]
    pub cli: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandContract {
    pub id: String,
    pub scope: String,
    pub contract_version: u32,
    pub declared: Declared,
    pub audience: Audience,
    #[serde(default)]
    pub backend: Option<String>,
    pub purpose: String,
    pub fits: Vec<String>,
    pub does_not_fit: Vec<String>,
    pub effects: Vec<Effect>,
    pub required_capabilities: Vec<String>,
    pub resources: Vec<ResourceSelector>,
    pub preconditions: Vec<String>,
    pub authority: String,
    pub idempotency: String,
    pub recovery: String,
    pub completion_signals: Vec<String>,
    pub artifact_policy: String,
    pub follow_ups: Vec<String>,
    pub input_schema: Value,
    pub output_schema: Value,
    pub errors: Vec<ErrorDoc>,
    pub examples: Vec<Example>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Neighbor {
    pub scope: String,
    pub distinction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoutingExample {
    pub request: String,
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScopeIndex {
    pub id: String,
    pub purpose: String,
    pub resource_boundary: String,
    pub delivery: String,
    pub neighbors: Vec<Neighbor>,
    pub routing_examples: Vec<RoutingExample>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Catalog {
    pub catalog_version: u32,
    pub scopes: Vec<ScopeIndex>,
    pub commands: Vec<CommandContract>,
    #[serde(skip)]
    hash: String,
}

const SOURCE: &str = include_str!("catalog.json");

impl Catalog {
    /// The catalog compiled into this binary. Invalid documentation is a
    /// build defect, so it panics on first use and in every test run.
    pub fn compiled() -> &'static Catalog {
        static CATALOG: OnceLock<Catalog> = OnceLock::new();
        CATALOG.get_or_init(|| {
            let source = serde_json::from_str(SOURCE).expect("catalog.json is JSON");
            Catalog::from_value(source).unwrap_or_else(|error| panic!("catalog.json: {error}"))
        })
    }

    pub fn from_value(source: Value) -> Result<Catalog, String> {
        let mut catalog: Catalog = serde_json::from_value(source)
            .map_err(|error| format!("malformed catalog: {error}"))?;
        catalog.validate()?;
        for command in &mut catalog.commands {
            let words = command.cli_words();
            let domain_owned = command.domain_owned();
            for example in &mut command.examples {
                example.cli = cli_line(&words, &example.arguments, domain_owned);
            }
        }
        let canonical = canonical_json(&serde_json::to_value(&catalog).expect("catalog value"));
        catalog.hash = format!("sha256:{}", crate::digest::sha256_hex(&canonical));
        Ok(catalog)
    }

    pub fn hash(&self) -> &str {
        &self.hash
    }

    pub fn scope(&self, id: &str) -> Option<&ScopeIndex> {
        self.scopes.iter().find(|scope| scope.id == id)
    }

    pub fn command(&self, id: &str) -> Option<&CommandContract> {
        self.commands.iter().find(|command| command.id == id)
    }

    fn validate(&self) -> Result<(), String> {
        let mut scopes = BTreeSet::new();
        for scope in &self.scopes {
            if !scopes.insert(scope.id.as_str()) {
                return Err(format!("duplicate scope {}", scope.id));
            }
            for (field, text) in [
                ("purpose", &scope.purpose),
                ("resourceBoundary", &scope.resource_boundary),
                ("delivery", &scope.delivery),
            ] {
                if text.trim().is_empty() {
                    return Err(format!("scope {} lacks {field}", scope.id));
                }
            }
            if scope.neighbors.is_empty() || scope.routing_examples.is_empty() {
                return Err(format!(
                    "scope {} lacks neighbors or routing examples",
                    scope.id
                ));
            }
        }
        for scope in &self.scopes {
            let referenced = scope
                .neighbors
                .iter()
                .map(|n| &n.scope)
                .chain(scope.routing_examples.iter().map(|r| &r.scope));
            for other in referenced {
                if !scopes.contains(other.as_str()) {
                    return Err(format!("scope {} references undeclared {other}", scope.id));
                }
            }
        }
        let mut ids = BTreeSet::new();
        for command in &self.commands {
            if !ids.insert(command.id.as_str()) {
                return Err(format!("duplicate command {}", command.id));
            }
            if !scopes.contains(command.scope.as_str()) {
                return Err(format!(
                    "{} names undeclared scope {}",
                    command.id, command.scope
                ));
            }
            let action = command.id.strip_prefix(&format!("{}.", command.scope));
            if action.is_none_or(|action| action.is_empty()) {
                return Err(format!("{} is outside scope {}", command.id, command.scope));
            }
            command.validate_documentation()?;
        }
        Ok(())
    }
}

impl CommandContract {
    fn validate_documentation(&self) -> Result<(), String> {
        let missing = |field: &str| Err(format!("{} lacks {field}", self.id));
        for (field, text) in [
            ("purpose", &self.purpose),
            ("authority", &self.authority),
            ("idempotency", &self.idempotency),
            ("recovery", &self.recovery),
            ("artifactPolicy", &self.artifact_policy),
        ] {
            if text.trim().is_empty() {
                return missing(field);
            }
        }
        for (field, items) in [
            ("fits", &self.fits),
            ("doesNotFit", &self.does_not_fit),
            ("preconditions", &self.preconditions),
            ("completionSignals", &self.completion_signals),
            ("requiredCapabilities", &self.required_capabilities),
        ] {
            if items.is_empty() || items.iter().any(|item| item.trim().is_empty()) {
                return missing(field);
            }
        }
        if self.effects.is_empty() {
            return missing("effects");
        }
        if self.resources.is_empty() {
            return missing("resources");
        }
        if self.examples.is_empty() {
            return missing("examples");
        }
        if self.errors.is_empty() {
            return missing("errors");
        }
        for (field, schema) in [
            ("inputSchema", &self.input_schema),
            ("outputSchema", &self.output_schema),
        ] {
            if schema.get("type").and_then(Value::as_str) != Some("object") {
                return missing(field);
            }
        }
        if self.input_schema.get("additionalProperties") != Some(&Value::Bool(false)) {
            return Err(format!("{} inputSchema must be closed", self.id));
        }
        if self.contract_version == 0 {
            return missing("contractVersion");
        }
        Ok(())
    }

    /// CLI words after `rushdino`: scope, then each action segment.
    pub fn cli_words(&self) -> Vec<String> {
        self.id.split('.').map(str::to_owned).collect()
    }

    /// Inputs represented by one scalar or repeated string CLI flags.
    pub fn typed_flags(&self) -> Vec<(String, String, String)> {
        let Some(properties) = self.input_schema["properties"].as_object() else {
            return Vec::new();
        };
        properties
            .iter()
            .filter_map(|(name, schema)| {
                let kind = schema["type"].as_str()?;
                (matches!(kind, "string" | "integer" | "boolean")
                    || kind == "array" && schema["items"]["type"] == "string")
                    .then(|| {
                        let description = schema["description"].as_str().unwrap_or_default();
                        (name.clone(), kind.to_owned(), description.to_owned())
                    })
            })
            .collect()
    }

    pub fn cli_flag(&self, name: &str) -> String {
        self.input_schema["properties"][name]["x-cli-flag"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| kebab(name))
    }

    /// These operations keep admission and replay at their product domain,
    /// independently of command-task execution receipts.
    pub fn domain_owned(&self) -> bool {
        matches!(self.scope.as_str(), "task" | "run")
    }

    pub fn canonical_arguments(&self, mut arguments: Value) -> Value {
        if let (Some(object), Some(properties)) = (
            arguments.as_object_mut(),
            self.input_schema["properties"].as_object(),
        ) {
            for (name, schema) in properties {
                if let Some(default) = schema.get("default") {
                    object
                        .entry(name.clone())
                        .or_insert_with(|| default.clone());
                }
            }
        }
        arguments
    }

    /// The operator help text, also returned by `catalog.describe`.
    pub fn help(&self) -> String {
        let mut out = String::new();
        let usage = self.cli_words().join(" ");
        let _ = writeln!(out, "{} (contract v{})", self.id, self.contract_version);
        let _ = writeln!(out, "{}\n", self.purpose);
        let legacy_output = if self.domain_owned() { "" } else { " [--json]" };
        let task_binding = if self.domain_owned() {
            ""
        } else {
            " [--task-id <id>]"
        };
        let _ = writeln!(out, "Usage: rushdino {usage} [flags] [--args-file <path> | --args-json <object>] [--request-id <id>]{task_binding}{legacy_output}\n");
        let flags = self.typed_flags();
        if !flags.is_empty() {
            let _ = writeln!(out, "Flags:");
            for (name, kind, description) in flags {
                let flag = self.cli_flag(&name);
                let default = self.input_schema["properties"][&name]
                    .get("default")
                    .map(|value| format!(" (default: {value})"))
                    .unwrap_or_default();
                let repeat = if kind == "array" { " (repeatable)" } else { "" };
                let _ = writeln!(out, "  --{flag} <{kind}>  {description}{default}{repeat}");
            }
            let _ = writeln!(out);
        }
        self.write_semantics(&mut out);
        let _ = writeln!(out, "Examples:");
        for example in &self.examples {
            let _ = writeln!(out, "  # {}", example.description);
            let _ = writeln!(out, "  {}", example.cli);
        }
        let _ = writeln!(
            out,
            "\nExit codes: 0 succeeded, 2 invalid invocation, 3 authority refusal, 4 state or request conflict, 5 execution failure, 6 pending after bounded wait, 7 unavailable transport/backend or unknown outcome."
        );
        out
    }

    /// The description a JEV selection receives for this command.
    pub fn candidate_description(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} v{}: {}",
            self.id, self.contract_version, self.purpose
        );
        self.write_semantics(&mut out);
        out
    }

    fn write_semantics(&self, out: &mut String) {
        let list = |out: &mut String, title: &str, items: &[String]| {
            let _ = writeln!(out, "{title}:");
            for item in items {
                let _ = writeln!(out, "  - {item}");
            }
        };
        list(out, "Use when", &self.fits);
        list(out, "Do not use when", &self.does_not_fit);
        let effects: Vec<String> = self.effects.iter().map(|e| e.label().to_owned()).collect();
        list(out, "Effects", &effects);
        let resources: Vec<String> = self
            .resources
            .iter()
            .map(|r| format!("{}: {}", r.resource, r.selector))
            .collect();
        list(out, "Resources", &resources);
        list(out, "Required capabilities", &self.required_capabilities);
        list(out, "Preconditions", &self.preconditions);
        let _ = writeln!(out, "Authority: {}", self.authority);
        let _ = writeln!(out, "Retry and request identity: {}", self.idempotency);
        let _ = writeln!(out, "Recovery: {}", self.recovery);
        list(out, "Completion signals", &self.completion_signals);
        let _ = writeln!(out, "Artifacts: {}", self.artifact_policy);
        if !self.follow_ups.is_empty() {
            list(out, "Follow-up commands", &self.follow_ups);
        }
        let _ = writeln!(out);
    }
}

impl ScopeIndex {
    /// Scope help listing the commands visible to the reader.
    pub fn help(&self, commands: &[&CommandContract]) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}: {}\n", self.id, self.purpose);
        let _ = writeln!(out, "Resource boundary: {}", self.resource_boundary);
        let _ = writeln!(out, "Delivery: {}\n", self.delivery);
        let _ = writeln!(out, "Commands:");
        if commands.is_empty() {
            let _ = writeln!(out, "  (none documented yet)");
        }
        for command in commands {
            let _ = writeln!(
                out,
                "  rushdino {}  {}",
                command.cli_words().join(" "),
                command.purpose
            );
        }
        let _ = writeln!(out, "\nNeighboring scopes:");
        for neighbor in &self.neighbors {
            let _ = writeln!(out, "  {}: {}", neighbor.scope, neighbor.distinction);
        }
        let _ = writeln!(out, "\nRouting examples:");
        for example in &self.routing_examples {
            let _ = writeln!(out, "  \"{}\" -> {}", example.request, example.scope);
        }
        out
    }
}

pub fn kebab(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn cli_line(words: &[String], arguments: &Value, domain_owned: bool) -> String {
    let mut line = format!("rushdino {}", words.join(" "));
    if domain_owned {
        let _ = write!(
            line,
            " --args-json '{}'",
            arguments.to_string().replace('\'', "'\\''")
        );
        return line;
    }
    let Some(arguments) = arguments.as_object() else {
        return line;
    };
    if arguments.values().any(|v| v.is_array() || v.is_object()) {
        let _ = write!(
            line,
            " --args-file args.json  # args.json: {}",
            Value::Object(arguments.clone())
        );
        return line;
    }
    for (name, value) in arguments {
        let value = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let _ = write!(line, " --{} {value}", kebab(name));
    }
    line
}

/// JSON with recursively sorted keys, independent of serde_json features.
pub fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .into_iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        Value::String(key.clone()),
                        canonical_json(&map[key])
                    )
                })
                .collect();
            format!("{{{}}}", body.join(","))
        }
        Value::Array(items) => {
            let body: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", body.join(","))
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "contract_tests.rs"]
mod tests;
