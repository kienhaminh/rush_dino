//! Temporary empty-list compatibility handlers for Desktop secondary panels not yet rebuilt.
//! Remove each route from `router.rs` as its real domain module is implemented.
use axum::Json;
use serde_json::{Value, json};

pub(crate) async fn empty_items() -> Json<Value> {
    Json(json!({ "items": [] }))
}

pub(crate) async fn empty_vec() -> Json<Value> {
    Json(Value::Array(Vec::new()))
}
