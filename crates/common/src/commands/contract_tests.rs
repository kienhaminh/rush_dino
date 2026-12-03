//! The shipped command contracts. Failure modes:
//! 1. an operator-only command leaks as task-visible;
//! 2. a delivered command accepts open-ended unknown parameters;
//! 3. retired `machine.*` contracts reappear in the catalog.
use super::*;

#[test]
fn delivered_contracts_reject_unknown_inputs_and_exclude_machine_commands() {
    let catalog = Catalog::compiled();
    for id in [
        "machine.status",
        "machine.cleanup",
        "machine.usage",
        "machine.scan",
    ] {
        assert!(catalog.command(id).is_none(), "retired command {id} still present");
    }
    assert!(
        catalog.scopes.iter().all(|scope| scope.id != "machine"),
        "retired scope `machine` still present"
    );
    for contract in catalog
        .commands
        .iter()
        .filter(|contract| contract.declared == Declared::Delivered)
    {
        assert_eq!(
            contract.input_schema["additionalProperties"],
            Value::Bool(false),
            "{}",
            contract.id
        );
    }
}
