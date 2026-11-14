//! The shipped `machine` contracts. Failure modes:
//! 1. a cleanup shares the read capability, so whoever may read the host's status may also
//!    empty its caches;
//! 2. a cleanup is documented as an observation;
//! 3. an agent can see an operator-only command in `catalog.list`.
use super::*;

#[test]
fn machine_cleanup_is_an_operator_only_administration_not_a_read() {
    let catalog = Catalog::compiled();
    let status = catalog.command("machine.status").expect("machine.status");
    let cleanup = catalog.command("machine.cleanup").expect("machine.cleanup");
    assert_eq!(status.effects, [Effect::Observation]);
    assert_eq!(status.audience, Audience::Task);
    assert_ne!(cleanup.effects, [Effect::Observation]);
    assert_eq!(cleanup.audience, Audience::Operator);
    assert_ne!(cleanup.required_capabilities, status.required_capabilities);
    for contract in [status, cleanup] {
        assert_eq!(contract.declared, Declared::Delivered, "{}", contract.id);
        assert_eq!(
            contract.input_schema["additionalProperties"],
            Value::Bool(false),
            "{}",
            contract.id
        );
    }
}
