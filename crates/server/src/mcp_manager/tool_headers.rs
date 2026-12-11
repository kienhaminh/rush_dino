//! Streamable HTTP request headers mirrored from the JSON-RPC body (MCP 2026-07-28):
//! `Mcp-Name` and the `Mcp-Param-{Name}` headers a tool asks for with `x-mcp-header`,
//! and the Base64 sentinel encoding for values that are not plain header text.

use base64::Engine as _;
use serde_json::{Map, Value};

const ANNOTATION: &str = "x-mcp-header";
/// Largest integer a JavaScript number holds exactly (2^53 - 1).
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// One tool argument the server wants mirrored into `Mcp-Param-{name}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HeaderParam {
    /// The name portion of the header, as the schema spells it.
    pub(super) name: String,
    /// The chain of `properties` keys leading to the argument.
    pub(super) path: Vec<String>,
}

/// Reads the `x-mcp-header` annotations of a tool's `inputSchema`. An annotation that breaks a
/// rule of the spec makes the whole tool invalid: the caller drops it and logs the reason.
pub(super) fn header_params(input_schema: &Value) -> Result<Vec<HeaderParam>, String> {
    let mut params = Vec::new();
    collect_reachable(input_schema, &mut Vec::new(), &mut params)?;
    let total = count_annotations(input_schema);
    if total != params.len() {
        return Err(format!(
            "`{ANNOTATION}` may only annotate properties reached through `properties` keys \
             ({total} annotations, {} reachable)",
            params.len()
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for param in &params {
        if !seen.insert(param.name.to_ascii_lowercase()) {
            return Err(format!("`{ANNOTATION}` name `{}` is repeated", param.name));
        }
    }
    Ok(params)
}

fn collect_reachable(
    schema: &Value,
    path: &mut Vec<String>,
    out: &mut Vec<HeaderParam>,
) -> Result<(), String> {
    let Some(object) = schema.as_object() else {
        return Ok(());
    };
    if let Some(annotation) = object.get(ANNOTATION) {
        if path.is_empty() {
            return Err(format!("`{ANNOTATION}` cannot annotate the schema root"));
        }
        let name = annotation
            .as_str()
            .ok_or_else(|| format!("`{ANNOTATION}` at `{}` is not a string", path.join(".")))?;
        if name.is_empty() || !name.bytes().all(is_tchar) {
            return Err(format!(
                "`{ANNOTATION}` `{name}` at `{}` is not an HTTP header token",
                path.join(".")
            ));
        }
        if !is_primitive(object) {
            return Err(format!(
                "`{ANNOTATION}` at `{}` annotates a property that is not a string, integer or boolean",
                path.join(".")
            ));
        }
        out.push(HeaderParam {
            name: name.to_owned(),
            path: path.clone(),
        });
    }
    if let Some(properties) = object.get("properties").and_then(Value::as_object) {
        for (key, child) in properties {
            path.push(key.clone());
            collect_reachable(child, path, out)?;
            path.pop();
        }
    }
    Ok(())
}

/// Every `x-mcp-header` key anywhere in the schema, so annotations under `items`, `oneOf`,
/// `$ref` targets and the like are caught. Property names inside a `properties` map are names,
/// not annotations.
fn count_annotations(value: &Value) -> usize {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(key, child)| match key.as_str() {
                ANNOTATION => 1,
                "properties" => child
                    .as_object()
                    .map_or(0, |props| props.values().map(count_annotations).sum()),
                _ => count_annotations(child),
            })
            .sum(),
        Value::Array(items) => items.iter().map(count_annotations).sum(),
        _ => 0,
    }
}

fn is_primitive(schema: &Map<String, Value>) -> bool {
    matches!(
        schema.get("type").and_then(Value::as_str),
        Some("string" | "integer" | "boolean")
    )
}

/// `tchar` from RFC 9110 section 5.6.2.
fn is_tchar(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// The `Mcp-Param-*` headers for one call, in schema order. A missing or `null` argument
/// leaves its header out.
pub(super) fn param_headers(params: &[HeaderParam], arguments: &Value) -> Vec<(String, String)> {
    params
        .iter()
        .filter_map(|param| {
            let mut value = arguments;
            for key in &param.path {
                value = value.get(key)?;
            }
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Bool(flag) => flag.to_string(),
                Value::Number(number) => {
                    let int = number.as_i64()?;
                    if int.unsigned_abs() > MAX_SAFE_INTEGER.unsigned_abs() {
                        return None;
                    }
                    int.to_string()
                }
                _ => return None,
            };
            Some((format!("Mcp-Param-{}", param.name), encode_value(&text)))
        })
        .collect()
}

/// A header value as sent: plain when it is visible ASCII with no surrounding whitespace,
/// otherwise `=?base64?…?=` over its UTF-8 bytes.
pub(super) fn encode_value(value: &str) -> String {
    let plain = value
        .bytes()
        .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
        && value.trim() == value
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if plain {
        value.to_owned()
    } else {
        format!(
            "=?base64?{}?=",
            base64::engine::general_purpose::STANDARD.encode(value.as_bytes())
        )
    }
}

#[cfg(test)]
#[path = "tool_headers_tests.rs"]
mod tests;
