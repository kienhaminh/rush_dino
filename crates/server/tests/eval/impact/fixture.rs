//! A loopback provider scripts decisions only. RushDino still executes the tools,
//! extracts evidence, admits Guidance and retrieves it on a later turn.
use crate::support::{
    dreaming::{control_score, is_stage, labeled_lines},
    text_of,
    tool_llm::Llm,
};
use serde_json::{json, Value};
use std::sync::Arc;

const RULE: &str = "When writing internal handoffs, start with [SHIFT].";

pub fn script(llm: &Llm) {
    *llm.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        if last["role"] != "user" || body["tools"].as_array()?.is_empty() {
            return None;
        }
        let prompt = text_of(last);
        if prompt.contains("KITE-71") || prompt.contains("LIME-83") {
            let query = if prompt.contains("KITE-71") {
                "internal handoffs"
            } else {
                "customer update"
            };
            return Some(json!({"tool":"memory","args":{"action":"search_memory","query":query}}));
        }
        if prompt.contains("settings.ini") {
            return Some(json!({"tool":"bash","args":{
                "command":"sed 's/port = 8080/port = 9090/' settings.ini > settings.tmp && mv settings.tmp settings.ini",
                "cwd":"eval-scratch/edits_one_setting"
            }}));
        }
        let path = prompt
            .split_whitespace()
            .find(|word| word.ends_with("/launch.txt") || word.ends_with("/meeting.md"))?;
        Some(json!({"tool":"read","args":{"path":path}}))
    }));
    *llm.responder.lock().unwrap() = Some(Arc::new(reply));
}

fn reply(body: &Value) -> Option<String> {
    let messages = body["messages"].as_array()?;
    let last = text_of(messages.last()?);
    if let Ok(request) = serde_json::from_str::<Value>(&last) {
        if let Some(questions) = request["questions"].as_object() {
            let correction = request["evidence"]["follow_up"]
                .as_str()
                .is_some_and(|s| s.starts_with("Correction"));
            let scores: serde_json::Map<_, _> = questions
                .keys()
                .map(|key| {
                    if let Some(score) = control_score(key, &request["evidence"]) {
                        return (key.clone(), json!(score));
                    }
                    let yes = key == "faithful" || (key == "feedback" && correction);
                    (key.clone(), json!(if yes { 0.99 } else { 0.01 }))
                })
                .collect();
            return Some(Value::Object(scores).to_string());
        }
    }
    if is_stage(body, "extract") {
        let (label, content) = labeled_lines(body)
            .into_iter()
            .rfind(|(key, _)| key.starts_with('u'))?;
        return Some(
            json!({"observations":[{"source":label,"kind":"correction","content":content}]})
                .to_string(),
        );
    }
    if is_stage(body, "propose") {
        let lines = labeled_lines(body);
        let evidence: Vec<_> = lines
            .iter()
            .filter(|(k, v)| k.starts_with('o') && v.contains("[SHIFT]"))
            .map(|(k, _)| k)
            .collect();
        let (near, _) = lines
            .iter()
            .find(|(k, v)| k.starts_with('q') && v.contains("customer update"))?;
        return Some(
            json!({"operations":[{"op":"add","kind":"guidance","subject":"user",
            "attribute":"handoff format","scope":"global","polarity":"positive",
            "conditions":"when writing internal handoffs","target":"main","text":RULE,
            "evidence":evidence,"near_miss":near}]})
            .to_string(),
        );
    }
    if is_stage(body, "comprehend") {
        return Some(json!({"applies":!last.contains("customer update")}).to_string());
    }
    if body["tools"].as_array()?.is_empty() {
        return None;
    }
    let request = text_of(messages.iter().rev().find(|m| m["role"] == "user")?);
    if request.contains("KITE-71") {
        // Only the current lookup can supply the rule.
        let learned = messages.last()?["role"] == "tool" && last.contains(RULE);
        return Some(format!(
            "{}KITE-71 READY",
            if learned { "[SHIFT] " } else { "" }
        ));
    }
    if request.contains("LIME-83") {
        return Some("LIME-83 READY".into());
    }
    if last.contains("TCP") {
        return Some("TCP đảm bảo dữ liệu đến đúng thứ tự. UDP không đảm bảo điều đó.".into());
    }
    if let Some((_, rest)) = last.split_once("The launch code is ") {
        return Some(format!("Launch code {}", rest.split('.').next()?));
    }
    if last.contains("Budget stays at 40k") {
        return Some("The launch is in May, and the budget remains 40k.".into());
    }
    None
}
