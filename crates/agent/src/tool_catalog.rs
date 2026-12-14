//! Model-facing declarations, compiled from crates/catalog/tools by build.rs.
use std::sync::LazyLock;

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: LazyLock<serde_json::Value>,
}

pub(crate) struct Discovery {
    pub summary: &'static str,
    pub aliases: &'static [&'static str],
    pub keywords: &'static str,
    pub examples: &'static [&'static str],
}

include!(concat!(env!("OUT_DIR"), "/tool_catalog.rs"));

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
