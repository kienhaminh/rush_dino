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
        "files.find",
        "files.search",
        "files.read",
        "files.write",
        "files.patch",
        "workspace.status",
        "workspace.diff",
        "workspace.isolate",
        "workspace.integrate",
        "approval.request",
        "approval.get",
        "approval.resolve",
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
fn shipped_catalog_and_handlers_assemble() {
    assert_eq!(
        build(
            Catalog::compiled().clone(),
            shipped_handlers(),
            Backends::unqualified()
        ),
        ""
    );
}

#[test]
fn executable_contract_without_handler_is_rejected() {
    let mut handlers = shipped_handlers();
    handlers.retain(|h| h.command_id() != "system.status");
    let error = build(
        Catalog::compiled().clone(),
        handlers,
        Backends::unqualified(),
    );
    assert!(error.contains("system.status"), "{error}");
}

#[test]
fn handler_without_contract_is_rejected() {
    let mut handlers = shipped_handlers();
    handlers.push(Arc::new(Fake("files.teleport", 1)));
    let error = build(
        Catalog::compiled().clone(),
        handlers,
        Backends::unqualified(),
    );
    assert!(error.contains("files.teleport"), "{error}");
}

#[test]
fn handler_for_another_contract_version_is_rejected() {
    let mut handlers = shipped_handlers();
    handlers.retain(|h| h.command_id() != "system.health");
    handlers.push(Arc::new(Fake("system.health", 2)));
    let error = build(
        Catalog::compiled().clone(),
        handlers,
        Backends::unqualified(),
    );
    assert!(
        error.contains("system.health") && error.contains('2'),
        "{error}"
    );
}

#[test]
fn duplicate_handler_is_rejected() {
    let mut handlers = shipped_handlers();
    handlers.push(Arc::new(Fake("catalog.list", 1)));
    let error = build(
        Catalog::compiled().clone(),
        handlers,
        Backends::unqualified(),
    );
    assert!(error.contains("catalog.list"), "{error}");
}

#[test]
fn reserved_contract_cannot_get_a_handler() {
    let mut handlers = shipped_handlers();
    handlers.push(Arc::new(Fake("system.stop", 1)));
    let error = build(
        Catalog::compiled().clone(),
        handlers,
        Backends::unqualified(),
    );
    assert!(error.contains("system.stop"), "{error}");
}

#[test]
fn backend_availability_decides_whether_a_handler_is_required() {
    let backends = Backends::with_available(&["process_supervisor"]);
    let error = build(Catalog::compiled().clone(), shipped_handlers(), backends);
    assert!(error.contains("exec.process"), "{error}");
    assert_eq!(
        build(
            Catalog::compiled().clone(),
            shipped_handlers(),
            Backends::unqualified()
        ),
        ""
    );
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

#[test]
fn catalog_hash_is_canonical_and_content_sensitive() {
    let compiled = Catalog::compiled();
    let pretty = serde_json::to_string_pretty(&source()).unwrap();
    let reparsed = Catalog::from_value(serde_json::from_str(&pretty).unwrap()).unwrap();
    assert_eq!(reparsed.hash(), compiled.hash());

    let mut changed = source();
    command_mut(&mut changed, "system.health")["purpose"] = json!("Something else entirely.");
    assert_ne!(
        Catalog::from_value(changed).unwrap().hash(),
        compiled.hash()
    );
}
