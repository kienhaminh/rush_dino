//! Rust argument types own the wire schema. Only catalog wording reaches the model.
pub use rushdino_catalog::tools::*;
use serde_json::{json, Value};

pub fn parameters<T: crate::TypedTool>() -> Value {
    render(T::SPEC, crate::tool_contract::derive_schema::<T::Args>)
}

fn render(spec: &ToolSpec, derive: impl FnOnce() -> Value) -> Value {
    spec.cached_parameters(|| {
        let mut schema = derive();
        strip_doc_comments(&mut schema);
        for &(path, labels) in spec.choices {
            let node = field(&mut schema, spec.name, path);
            // Schemars groups undocumented unit variants together. Keep that group first,
            // then the individually documented constants in Rust declaration order.
            if let Some(values) = node.as_object_mut().and_then(|o| o.remove("enum")) {
                let (plain, named): (Vec<_>, Vec<_>) = values
                    .as_array()
                    .unwrap()
                    .iter()
                    .partition(|v| !labels.iter().any(|(key, _)| v.as_str() == Some(*key)));
                let mut options = Vec::new();
                if !plain.is_empty() {
                    options.push(json!({"type":"string", "enum":plain}));
                }
                options.extend(
                    named
                        .into_iter()
                        .map(|key| json!({"type":"string", "const":key})),
                );
                node.as_object_mut().unwrap().remove("type");
                node["oneOf"] = Value::Array(options);
            }
            for &(key, description) in labels {
                let option = node["oneOf"]
                    .as_array_mut()
                    .and_then(|items| items.iter_mut().find(|v| v["const"] == key))
                    .unwrap_or_else(|| panic!("unknown choice {}.{path}.{key}", spec.name));
                option["description"] = description.into();
            }
        }
        for &(path, description) in spec.fields {
            field(&mut schema, spec.name, path)["description"] = description.into();
        }
        schema.sort_all_objects();
        schema
    })
}

fn field<'a>(schema: &'a mut Value, name: &str, path: &str) -> &'a mut Value {
    schema
        .pointer_mut(&format!("/properties/{path}"))
        .filter(|v| v.is_object())
        .unwrap_or_else(|| panic!("unknown catalog field {name}.{path}"))
}

fn strip_doc_comments(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("description").is_some_and(Value::is_string) {
                map.remove("description");
            }
            map.values_mut().for_each(strip_doc_comments);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_doc_comments),
        _ => {}
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn check_schema<T: crate::TypedTool>() {
    let actual = parameters::<T>();
    assert_eq!(actual["type"], "object");
    let encoded = actual.to_string();
    for keyword in ["$ref", "$schema", "$defs", "definitions"] {
        assert!(
            !encoded.contains(&format!("\"{keyword}\"")),
            "unresolved {keyword} in {}",
            T::SPEC.name
        );
    }
    if let Some(required) = actual["required"].as_array() {
        for key in required {
            assert!(
                actual["properties"].get(key.as_str().unwrap()).is_some(),
                "missing required field {key} in {}",
                T::SPEC.name
            );
        }
    }
}
