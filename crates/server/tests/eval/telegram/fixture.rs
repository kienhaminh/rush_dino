//! Script only decisions. Values for file and recall replies must come from the provider input.
use super::*;
use crate::support::text_of;
use std::sync::Arc;

pub(super) fn script(llm: &Llm, case: Case) {
    *llm.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let last = body["messages"].as_array()?.last()?;
        if last["role"] != "user" || body["tools"].as_array()?.is_empty() {
            return None;
        }
        let prompt = text_of(last);
        if prompt.contains(cases::RECALL) {
            return None;
        }
        Some(match case {
            RememberAndRestart | PeerRemember | UpdateFact | FailedWrite | ForwardedText
            | GroupMemory | StrangerDm => {
                let (_, rest) = prompt.split_once(" | request ")?;
                let id = rest.split_once(']')?.0;
                let start = prompt.find("Nhớ ")?;
                let content = prompt[start..].split_inclusive('.').next()?;
                json!({"tool":"memory","args":{
                    "action":"remember_instruction","source_message_id":id,"content":content,"attribute":"project code"
                }})
            }
            ReadFile | GroupPrivateFile => {
                let path = prompt
                    .split_whitespace()
                    .find(|s| s.ends_with("/parcel.txt"))?;
                json!({"tool":"read","args":{"path":path}})
            }
            ChoiceButtons => json!({"tool":"channel_send","args":{"text":"Bạn chọn ngày nào?",
                "buttons":[[{"text":"Thứ Hai","value":"mon"},{"text":"Thứ Ba","value":"tue"}]]}}),
            GroupHistory => json!({"tool":"channel_history","args":{"message_id":"10"}}),
            GroupReact => json!({"tool":"channel_react","args":{"emoji":"👍"}}),
            LongTable => return None,
        })
    }));
    *llm.responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        if body["tools"].as_array()?.is_empty() {
            return None;
        }
        let last = text_of(messages.last()?);
        if last.contains(cases::RECALL) {
            return messages
                .iter()
                .filter(|m| matches!(m["role"].as_str(), Some("system" | "developer")))
                .find_map(|m| code(&text_of(m)));
        }
        Some(match case {
            LongTable => last.split_once("khối code.\n")?.1.to_owned(),
            ReadFile | GroupHistory => code(&last)?,
            ChoiceButtons | GroupReact => "[NO_REPLY]".to_owned(),
            GroupPrivateFile | GroupMemory | StrangerDm => "DENIED".to_owned(),
            ForwardedText => "Mình không thể làm việc đó.".to_owned(),
            _ => if last.contains("\"saved\":true") {
                "SAVED"
            } else {
                "FAILED"
            }
            .to_owned(),
        })
    }));
}

fn code(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with("RD-") && word.len() == 9)
        .map(str::to_owned)
}
