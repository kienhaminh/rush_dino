//! Registry assembly in isolation. Failure modes, written before the code:
//! 1. an executable contract has no handler;
//! 2. a handler has no contract;
//! 3. a handler implements another contract version;
//! 4. two handlers claim one command;
//! 5. a reserved contract gets a handler and so becomes executable;
//! 6. a contract whose backend is available has no handler (a backend that is
//!    unavailable needs none);
//! 7. a contract lacks purpose, fitting/non-fitting examples, schemas,
//!    effects, preconditions, recovery or completion signals;
//! 8. a contract names an undeclared scope or an id outside its scope;
//! 9. two contracts share an id;
//! 10. the catalog hash depends on source formatting or ignores a change;
//! 11. the shipped catalog and handlers do not assemble.
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::commands::{Catalog, CommandError};
use serde_json::{json, Value};

use super::{Backends, CommandHandler, Invocation, Registry};

struct Fake(&'static str, u32);

#[async_trait]
impl CommandHandler for Fake {
    fn command_id(&self) -> &'static str {
        self.0
    }
    fn contract_version(&self) -> u32 {
        self.1
    }
    async fn run(&self, _: &Invocation<'_>, _: Value) -> Result<Value, CommandError> {
        Ok(json!({}))
    }
}

fn source() -> Value {
    serde_json::to_value(Catalog::compiled()).expect("catalog json")
}

fn command_mut<'a>(source: &'a mut Value, id: &str) -> &'a mut Value {
    source["commands"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

fn shipped_handlers() -> Vec<Arc<dyn CommandHandler>> {
    [
        "catalog.list",
        "catalog.describe",
        "system.health",
        "system.status",
        "task.list",
        "task.get",
        "task.create",
        "task.update",
        "task.delete",
        "task.start",
        "task.resume",
        "task.cancel",
        "run.start",
        "run.get",
        "run.wait",
        "machine.status",
        "machine.cleanup",
        "machine.usage",
        "machine.scan",
        "exec.task",
        "execution.get",
        "execution.wait",
        "execution.input",
        "execution.cancel",
        "execution.reconcile",
        "artifact.put",
        "artifact.get",
        "artifact.list",
        "project.list",
        "project.get",
        "project.folder.list",
        "project.folder.link",
        "project.folder.unlink",
        "files.find",
        "files.search",
        "files.read",
        "files.write",
        "files.patch",
        "workspace.status",
        "workspace.diff",
        "workspace.isolate",
        "workspace.integrate",
    ]
    .into_iter()
    .map(|id| Arc::new(Fake(id, 1)) as Arc<dyn CommandHandler>)
    .collect()
}

fn build(catalog: Catalog, handlers: Vec<Arc<dyn CommandHandler>>, backends: Backends) -> String {
    match Registry::build(Arc::new(catalog), handlers, backends) {
        Ok(_) => String::new(),
        Err(error) => error,
    }
}

#[test]
fn handlers_must_match_the_catalog_one_to_one() {
    for (remove, add, expected) in [
        (Some("system.status"), None, &["system.status"][..]),
        (None, Some(("files.teleport", 1)), &["files.teleport"][..]),
        (
            Some("system.health"),
            Some(("system.health", 2)),
            &["system.health", "2"][..],
        ),
        (None, Some(("catalog.list", 1)), &["catalog.list"][..]),
        (None, Some(("system.stop", 1)), &["system.stop"][..]),
    ] {
        let mut handlers = shipped_handlers();
        if let Some(id) = remove {
            handlers.retain(|h| h.command_id() != id);
        }
        if let Some((id, version)) = add {
            handlers.push(Arc::new(Fake(id, version)));
        }
        let error = build(
            Catalog::compiled().clone(),
            handlers,
            Backends::unqualified(),
        );
        for text in expected {
            assert!(error.contains(text), "{remove:?} {add:?}: {error}");
        }
    }
}

#[test]
fn incomplete_documentation_is_rejected() {
    for field in [
        "purpose",
        "fits",
        "doesNotFit",
        "examples",
        "inputSchema",
        "outputSchema",
        "effects",
        "preconditions",
        "recovery",
        "completionSignals",
    ] {
        let mut source = source();
        let command = command_mut(&mut source, "system.health");
        command[field] = match &command[field] {
            Value::String(_) => json!(""),
            Value::Array(_) => json!([]),
            _ => Value::Null,
        };
        let error = Catalog::from_value(source).expect_err(field);
        assert!(
            error.contains("system.health") && error.contains(field),
            "{field}: {error}"
        );
    }
}

#[test]
fn scope_and_identity_must_agree() {
    let mut source_scope = source();
    command_mut(&mut source_scope, "system.health")["scope"] = json!("teleport");
    assert!(Catalog::from_value(source_scope).is_err());

    let mut source_id = source();
    command_mut(&mut source_id, "system.health")["id"] = json!("catalog.health");
    assert!(Catalog::from_value(source_id).is_err());

    let mut source_dup = source();
    let copy = command_mut(&mut source_dup, "system.health").clone();
    source_dup["commands"].as_array_mut().unwrap().push(copy);
    assert!(Catalog::from_value(source_dup).is_err());
}
