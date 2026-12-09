use serde_json::json;

use super::{encode_value, header_params, param_headers, HeaderParam};

#[test]
fn reads_annotations_reached_through_properties() {
    let schema = json!({
        "type": "object",
        "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "query": {"type": "string"},
            "target": {
                "type": "object",
                "properties": {"tenant": {"type": "integer", "x-mcp-header": "Tenant"}}
            }
        }
    });
    let params = header_params(&schema).unwrap();
    assert_eq!(
        params,
        vec![
            HeaderParam {
                name: "Region".into(),
                path: vec!["region".into()]
            },
            HeaderParam {
                name: "Tenant".into(),
                path: vec!["target".into(), "tenant".into()]
            },
        ]
    );
    let headers = param_headers(
        &params,
        &json!({"region": "us-west1", "target": {"tenant": 42}}),
    );
    assert_eq!(
        headers,
        vec![
            ("Mcp-Param-Region".to_owned(), "us-west1".to_owned()),
            ("Mcp-Param-Tenant".to_owned(), "42".to_owned()),
        ]
    );
    assert!(param_headers(&params, &json!({"region": null})).is_empty());
}

#[test]
fn rejects_annotations_the_spec_forbids() {
    let cases = [
        json!({"properties": {"a": {"type": "array", "items": {"type": "string", "x-mcp-header": "A"}}}}),
        json!({"properties": {"a": {"oneOf": [{"type": "string", "x-mcp-header": "A"}]}}}),
        json!({"properties": {"a": {"type": "number", "x-mcp-header": "A"}}}),
        json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
        json!({"properties": {"a": {"type": "string", "x-mcp-header": "Bad Name"}}}),
        json!({"properties": {
            "a": {"type": "string", "x-mcp-header": "Same"},
            "b": {"type": "string", "x-mcp-header": "same"}
        }}),
        json!({"$defs": {"x": {"type": "string", "x-mcp-header": "A"}}, "properties": {}}),
    ];
    for schema in cases {
        assert!(header_params(&schema).is_err(), "{schema}");
    }
    let named = json!({"properties": {"x-mcp-header": {"type": "string"}}});
    assert_eq!(header_params(&named).unwrap(), vec![]);
}

#[test]
fn encodes_values_that_are_not_plain_header_text() {
    assert_eq!(encode_value("us-west1"), "us-west1");
    assert_eq!(
        encode_value("Hello, 世界"),
        "=?base64?SGVsbG8sIOS4lueVjA==?="
    );
    assert_eq!(encode_value(" padded "), "=?base64?IHBhZGRlZCA=?=");
    assert_eq!(encode_value("line1\nline2"), "=?base64?bGluZTEKbGluZTI=?=");
    assert_eq!(
        encode_value("=?base64?literal?="),
        "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="
    );
}
