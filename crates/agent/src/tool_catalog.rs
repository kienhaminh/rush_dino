//! Model-facing declarations, compiled from crates/catalog/tools by rushdino-catalog.
pub use rushdino_catalog::tools::*;

/// Check the wire shape against Rust argument types. Prose belongs to YAML.
#[cfg(any(test, feature = "test-support"))]
pub fn check_schema<T: crate::TypedTool>() {
    use serde_json::Value;
    fn shape(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if map.get("description").is_some_and(Value::is_string) {
                    map.remove("description");
                }
                map.values_mut().for_each(shape);
            }
            Value::Array(items) => items.iter_mut().for_each(shape),
            _ => {}
        }
    }
    let mut yaml = T::SPEC.parameters.clone();
    let mut rust = crate::tool_contract::schema_for_type::<T::Args>();
    shape(&mut yaml);
    shape(&mut rust);
    assert_eq!(
        yaml,
        rust,
        "{}.yaml differs from Rust arguments",
        T::SPEC.name
    );
}
