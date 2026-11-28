use std::future::Future;

use serde_json::Value;

use super::{bound_pool, call_key, flush, frame_path, with_root, FRAME_PATH};

pub(super) fn bump(frame: &mut Value) {
    let next = frame["gen"].as_u64().unwrap_or(0).saturating_add(1);
    frame["gen"] = serde_json::json!(next);
}

fn strip_links(frame: &mut Value) {
    if let Some(object) = frame.as_object_mut() {
        object.remove("__parent");
        object.remove("__key");
    }
}

pub(super) fn object_entry<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    if !value.is_object() {
        *value = serde_json::json!({});
    }
    let map = value.as_object_mut().expect("json object");
    if !map.get(key).is_some_and(Value::is_object) {
        map.insert(key.to_owned(), serde_json::json!({}));
    }
    map.get_mut(key).expect("json entry")
}

pub(super) fn frame_mut<'a>(root: &'a mut Value, path: &[String]) -> &'a mut Value {
    let mut cursor = root;
    for key in path {
        let react = object_entry(cursor, "react");
        let children = object_entry(react, "children");
        cursor = object_entry(children, key);
    }
    cursor
}

fn view_at(root: &Value, path: &[String]) -> Value {
    let mut frame = root.clone();
    for key in path {
        let mut next = frame["react"]["children"]
            .get(key)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        next["__key"] = Value::String(key.clone());
        next["__parent"] = frame;
        frame = next;
    }
    frame
}

pub fn current() -> Option<Value> {
    with_root(|root| view_at(root, &frame_path()))
}

pub fn update(mut checkpoint: Value) -> bool {
    strip_links(&mut checkpoint);
    bump(&mut checkpoint);
    let path = frame_path();
    with_root(|root| {
        if path.is_empty() {
            *root = checkpoint;
        } else {
            *frame_mut(root, &path) = checkpoint;
        }
        true
    })
    .unwrap_or(false)
}

/// Embed the suspended leaf in every saved caller frame before persisting the root.
pub fn snapshot() -> Option<Value> {
    let mut frame = current()?;
    while let Some(mut parent) = frame.as_object_mut()?.remove("__parent") {
        let key = frame.as_object_mut()?.remove("__key")?.as_str()?.to_owned();
        parent["active_call"] = Value::String(key.clone());
        parent["react"]["children"][key] = frame;
        frame = parent;
    }
    Some(frame)
}

fn delegate_key() -> Option<String> {
    call_key().or_else(|| current()?.get("active_call")?.as_str().map(str::to_owned))
}

pub fn child_metadata() -> Option<Value> {
    let key = delegate_key()?;
    current()?
        .get("react")?
        .get("children")?
        .get(&key)?
        .get("metadata")
        .cloned()
}

/// Records a delegation continuation on this call before any side effect.
pub fn ensure_child_metadata(metadata: Value) {
    set_child_metadata(metadata, false);
}

pub fn set_child_metadata(metadata: Value, replace: bool) {
    let Some(key) = delegate_key() else {
        return;
    };
    with_root(|root| {
        let frame = frame_mut(root, &frame_path());
        let react = object_entry(frame, "react");
        let children = object_entry(react, "children");
        let child = object_entry(children, &key);
        if replace || child.get("metadata").is_none() {
            child
                .as_object_mut()
                .expect("child frame")
                .insert("metadata".to_owned(), metadata);
        }
        bump(child);
    });
}

pub fn recorded_result(key: &str) -> Option<Value> {
    current()?
        .get("react")?
        .get("completed")?
        .get(key)
        .filter(|value| !value.is_null())
        .cloned()
}

pub fn note_started(key: &str) {
    let path = frame_path();
    with_root(|root| {
        let frame = frame_mut(root, &path);
        frame
            .as_object_mut()
            .expect("frame")
            .insert("active_call".to_owned(), Value::String(key.to_owned()));
        let react = object_entry(frame, "react");
        let started = object_entry(react, "started");
        started
            .as_object_mut()
            .expect("started")
            .insert(key.to_owned(), serde_json::json!(true));
    });
    with_root(|root| bump(frame_mut(root, &path)));
}

pub fn note_completed(key: &str, value: Value) {
    let path = frame_path();
    with_root(|root| {
        let frame = frame_mut(root, &path);
        let react = object_entry(frame, "react");
        let completed = object_entry(react, "completed");
        completed
            .as_object_mut()
            .expect("completed")
            .insert(key.to_owned(), value);
    });
    with_root(|root| bump(frame_mut(root, &path)));
}

fn started(key: &str) -> bool {
    current()
        .and_then(|frame| frame["react"]["started"].get(key).cloned())
        .is_some()
}

pub(crate) fn is_reread(tool: &str) -> bool {
    matches!(
        tool,
        "read" | "glob" | "grep" | "web_search" | "web_fetch" | "skill_search" | "skill_load"
    )
}

/// Whether a durable tool call may run again. A recorded result is reused by the dispatcher.
pub async fn resume_tool(tool: &str, key: &str) -> bool {
    if !started(key) || is_reread(tool) {
        return true;
    }
    let frame = current().unwrap_or_else(|| serde_json::json!({}));
    if tool == "bash" {
        if let Some(shell) = frame.get("active_shell") {
            let Some(id) = shell["id"].as_str() else {
                return false;
            };
            let Some(pool) = bound_pool() else {
                return false;
            };
            // A launch claim is resumable only through its detached owner's receipt.
            return sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM durable_shells WHERE id=?)",
            )
            .bind(id)
            .fetch_one(&*pool)
            .await
            .unwrap_or(false);
        }
        return frame.get("resume_request").is_some() || frame.get("external_process").is_some();
    }
    let child = frame["react"]["children"].get(key);
    frame.get("active_shell").is_some()
        || frame.get("resume_request").is_some()
        || frame.get("external_process").is_some()
        || child.is_some_and(|child| {
            child.get("active_shell").is_some()
                || child.get("resume_request").is_some()
                || child.get("external_process").is_some()
                || child.get("metadata").is_some()
        })
}

pub async fn child_scope<F: Future>(metadata: Value, future: F) -> F::Output {
    if current().is_none() {
        return future.await;
    }
    let key = delegate_key().expect("delegate tool frame");
    let inherit = with_root(|root| {
        let parent = view_at(root, &frame_path());
        parent.get("resume_request").is_some()
            && parent["active_call"].as_str() == Some(key.as_str())
    })
    .unwrap_or(false);
    let path = frame_path();
    with_root(|root| {
        let parent = frame_mut(root, &path);
        let resume = parent.get("resume_request").cloned();
        let engine = parent.get("engine").cloned();
        parent
            .as_object_mut()
            .expect("parent frame")
            .insert("active_call".to_owned(), Value::String(key.clone()));
        let react = object_entry(parent, "react");
        let children = object_entry(react, "children");
        let child = object_entry(children, &key);
        let child_map = child.as_object_mut().expect("child frame");
        if !child_map.contains_key("metadata") {
            child_map.insert("metadata".to_owned(), metadata);
        }
        if inherit && !child_map.contains_key("resume_request") {
            if let Some(request) = resume {
                child_map.insert("resume_request".to_owned(), request);
            }
        }
        if let Some(engine) = engine {
            child_map.entry("engine".to_owned()).or_insert(engine);
        }
    });
    with_root(|root| bump(frame_mut(root, &path)));
    let _ = flush().await;
    let mut path = frame_path();
    path.push(key.clone());
    let result = FRAME_PATH.scope(path, future).await;
    with_root(|root| {
        let parent = frame_mut(root, &frame_path());
        let still = parent
            .get("react")
            .and_then(|react| react.get("children"))
            .and_then(|children| children.get(&key))
            .and_then(|child| child.get("resume_request"))
            .is_some();
        if inherit && !still {
            parent
                .as_object_mut()
                .map(|object| object.remove("resume_request"));
        }
    });
    result
}
