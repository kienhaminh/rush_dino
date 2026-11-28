use rushdino_common::{AppError, Result};
use serde_json::Value;

use super::{
    frame::{bump, frame_mut, object_entry},
    store::OpenApproval,
    UNKNOWN_EFFECT,
};

pub(super) fn merge_chains_checked(existing: &mut Value, incoming: &Value) -> Result<()> {
    if !existing.is_object() || !incoming.is_object() {
        return Err(AppError::Agent("invalid approval checkpoint frame".into()));
    }
    let ledger = crate::managed_commands::merge_ledger(existing, incoming)?;
    merge_frame(existing, incoming);
    if let Some(ledger) = ledger {
        existing["managed_commands"] = ledger;
    }
    Ok(())
}

fn merge_frame(existing: &mut Value, incoming: &Value) {
    let incoming_gen = incoming["gen"].as_u64().unwrap_or(0);
    let existing_gen = existing["gen"].as_u64().unwrap_or(0);
    let newer = incoming_gen >= existing_gen;
    let saved_react = existing.get("react").cloned();
    if newer {
        let incoming_react = incoming.get("react").cloned();
        *existing = incoming.clone();
        if saved_react.is_some() || incoming_react.is_some() {
            let mut react = saved_react.unwrap_or_else(|| serde_json::json!({}));
            if let Some(incoming_react) = incoming_react {
                merge_react(&mut react, &incoming_react);
            }
            existing["react"] = react;
        }
    } else if let Some(incoming_react) = incoming.get("react") {
        merge_react(&mut existing["react"], incoming_react);
    }
}

fn merge_react(existing: &mut Value, incoming: &Value) {
    if !incoming.is_object() {
        return;
    }
    if !existing.is_object() {
        *existing = incoming.clone();
        return;
    }
    if let (Some(saved), Some(next)) = (
        existing["iteration"].as_u64(),
        incoming["iteration"].as_u64(),
    ) {
        if next != saved {
            if next > saved {
                *existing = incoming.clone();
            }
            return;
        }
    }
    let newer = incoming["gen"].as_u64().unwrap_or(0) >= existing["gen"].as_u64().unwrap_or(0);
    if newer {
        if let Some(object) = incoming.as_object() {
            for (key, value) in object {
                if key != "children" && key != "completed" && key != "started" {
                    existing[key] = value.clone();
                }
            }
        }
    }
    merge_object_union(&mut existing["completed"], &incoming["completed"]);
    merge_object_union(&mut existing["started"], &incoming["started"]);
    if let Some(children) = incoming.get("children").and_then(Value::as_object) {
        if !existing["children"].is_object() {
            existing["children"] = serde_json::json!({});
        }
        for (key, child) in children {
            if existing["children"].get(key).is_none() {
                existing["children"][key] = child.clone();
            } else {
                let mut slot = existing["children"][key].clone();
                merge_frame(&mut slot, child);
                existing["children"][key] = slot;
            }
        }
    }
}

fn merge_object_union(existing: &mut Value, incoming: &Value) {
    let Some(incoming) = incoming.as_object() else {
        return;
    };
    if !existing.is_object() {
        *existing = serde_json::json!({});
    }
    for (key, value) in incoming {
        if existing.get(key).is_none() {
            existing[key] = value.clone();
        }
    }
}

pub(super) fn has_other_inflight_frame(frame: &Value, claim_id: &str) -> bool {
    if frame
        .get("active_shell")
        .is_some_and(|shell| shell["id"].as_str() != Some(claim_id))
        || frame.get("external_process").is_some()
    {
        return true;
    }
    let react = &frame["react"];
    react["children"].as_object().is_some_and(|children| {
        children.iter().any(|(key, child)| {
            has_other_inflight_frame(child, claim_id)
                || (child.get("metadata").is_some()
                    && react["started"].get(key).is_some()
                    && react["completed"].get(key).is_none())
        })
    })
}

pub(super) fn settle_claimed_frame(root: &mut Value, call_path: &str, claim_id: &str) -> bool {
    let path: Vec<String> = call_path
        .split('/')
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .collect();
    let frame = frame_mut(root, &path);
    if frame["active_shell"]["id"].as_str() != Some(claim_id) {
        return false;
    }
    let key = frame["active_call"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            let completed = &frame["react"]["completed"];
            frame["react"]["started"]
                .as_object()?
                .keys()
                .find(|key| completed.get(*key).is_none())
                .cloned()
        });
    if let Some(object) = frame.as_object_mut() {
        object.remove("active_shell");
        object.remove("resume_request");
    }
    if let Some(key) = key {
        let react = object_entry(frame, "react");
        let completed = object_entry(react, "completed");
        completed.as_object_mut().expect("completed").insert(
            key,
            serde_json::json!([UNKNOWN_EFFECT, true, 0, null, "unknown"]),
        );
    }
    bump(frame);
    if !path.is_empty() {
        bump(root);
    }
    true
}

/// Puts each open approval on the frame that asked, so one sibling's answer does not release another.
pub fn stamp_approvals(checkpoint: &mut Value, approvals: &[OpenApproval]) {
    for approval in approvals {
        let value = serde_json::to_value(&approval.request).unwrap_or(Value::Null);
        if approval.call_path.is_empty() {
            checkpoint["resume_request"] = value;
            continue;
        }
        let mut cursor = &mut *checkpoint;
        for key in approval.call_path.split('/') {
            if key.is_empty() {
                continue;
            }
            let react = object_entry(cursor, "react");
            let children = object_entry(react, "children");
            cursor = object_entry(children, key);
        }
        cursor
            .as_object_mut()
            .expect("approval frame")
            .insert("resume_request".to_owned(), value);
    }
}
