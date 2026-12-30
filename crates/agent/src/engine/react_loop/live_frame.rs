use rushdino_common::models::{Message, Role, ToolCall};
use serde_json::Value;

/// Bind only a single, immediately preceding observation. Never look up the
/// newest frame on the device: it may be newer than what the model saw.
pub(super) fn bind(messages: &[Message], calls: &mut [ToolCall]) {
    let ([.., assistant, result], [call]) = (messages, calls) else {
        return;
    };
    if call.name != "computer_use"
        || call.arguments["action"] != "background"
        || call.arguments["live"] != true
        || call.arguments.get("frame_id").is_some()
        || !matches!(
            call.arguments["operation"].as_str(),
            Some("click" | "clicks" | "type" | "scroll")
        )
        || assistant.role != Role::Assistant
        || result.role != Role::Tool
    {
        return;
    }
    let Some([source]) = assistant.tool_calls.as_deref() else {
        return;
    };
    let Some(window) = call.arguments["window_id"].as_u64() else {
        return;
    };
    let named_tree =
        source.arguments["action"] == "background_windows" && source.arguments["app"].is_string();
    if source.name != call.name
        || source.id != result.id
        || (!named_tree
            && (source.arguments["action"] != "background"
                || source.arguments["live"] != true
                || (call.arguments["operation"] == "clicks"
                    && source.arguments["operation"] != "tree")
                || source.arguments["window_id"] != window))
    {
        return;
    }
    let Ok(frame) = serde_json::from_str::<Value>(&result.content) else {
        return;
    };
    if frame["window_id"] == window && frame["frame_id"].is_string() {
        call.arguments["frame_id"] = frame["frame_id"].clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_fill_missing_id_from_same_window_and_matching_call() {
        let mut source = Message::new("a", Role::Assistant, "");
        let mut call = ToolCall {
            id: "c".into(),
            name: "computer_use".into(),
            arguments: json!({"action":"background","operation":"tree","live":true,"window_id":7}),
        };
        source.tool_calls = Some(vec![call.clone()]);
        let result = Message::new("c", Role::Tool, r#"{"window_id":7,"frame_id":"seen"}"#);
        let mut history = vec![source, result];
        call.arguments["operation"] = json!("clicks");
        let mut sequence = [call.clone()];
        bind(&history, &mut sequence);
        assert_eq!(sequence[0].arguments["frame_id"], "seen");
        let mut named = history.clone();
        named[0].tool_calls.as_mut().unwrap()[0].arguments =
            json!({"action":"background_windows","app":"Calculator"});
        let mut sequence = [call.clone()];
        bind(&named, &mut sequence);
        assert_eq!(sequence[0].arguments["frame_id"], "seen");
        sequence[0].arguments =
            json!({"action":"background","operation":"clicks","live":true,"window_id":8});
        bind(&named, &mut sequence);
        assert!(sequence[0].arguments.get("frame_id").is_none());
        let mut screenshot = history.clone();
        screenshot[0].tool_calls.as_mut().unwrap()[0].arguments["operation"] = json!("screenshot");
        let mut sequence = [call.clone()];
        bind(&screenshot, &mut sequence);
        assert!(sequence[0].arguments.get("frame_id").is_none());
        call.arguments["operation"] = json!("type");
        let mut calls = [call.clone()];
        bind(&history, &mut calls);
        assert_eq!(calls[0].arguments["frame_id"], "seen");
        calls[0].arguments["frame_id"] = json!("old");
        bind(&history, &mut calls);
        assert_eq!(calls[0].arguments["frame_id"], "old");
        calls[0] = call.clone();
        calls[0].arguments["window_id"] = json!(8);
        bind(&history, &mut calls);
        assert!(calls[0].arguments.get("frame_id").is_none());
        calls[0] = call;
        history[1].id = "other".into();
        bind(&history, &mut calls);
        assert!(calls[0].arguments.get("frame_id").is_none());
    }
}
