use std::collections::HashSet;

use rushdino_common::models::{Message, Role};

use super::{
    convert_responses_messages, normalize_responses_tool_call_id, stable_responses_message_id,
    ConvertResponsesMessagesOptions,
};

#[test]
fn composite_tool_ids_are_bounded_ascii_and_distinct_after_long_prefixes() {
    let repeated_call_id = "call_0".repeat(20);
    let first = format!("{repeated_call_id}|fc_{}é", "a".repeat(100));
    let second = format!("{repeated_call_id}|fc_{}ö", "a".repeat(100));

    let first_normalized = normalize_responses_tool_call_id(&first, true);
    let second_normalized = normalize_responses_tool_call_id(&second, true);
    let (first_call, first_item) = first_normalized.split_once('|').unwrap();
    let (second_call, second_item) = second_normalized.split_once('|').unwrap();

    assert_ne!(first_call, second_call);
    assert_ne!(first_item, second_item);
    for id in [first_call, first_item, second_call, second_item] {
        assert!(id.len() <= 64, "{id}");
        assert!(id.is_ascii(), "{id}");
    }
    assert!(first_item.starts_with("fc_"));
    assert!(second_item.starts_with("fc_"));
}

#[test]
fn assistant_message_ids_remain_stable_across_array_shifts() {
    let assistant = Message::new("asst-uuid-1234", Role::Assistant, "Working on it.");
    let opts = ConvertResponsesMessagesOptions {
        include_system_prompt: false,
    };
    let providers = HashSet::new();

    let shorter = convert_responses_messages(
        &[Message::new("u1", Role::User, "Hello"), assistant.clone()],
        None,
        false,
        &providers,
        "openai-codex",
        &opts,
    );
    let longer = convert_responses_messages(
        &[
            Message::new("u0", Role::User, "Earlier"),
            Message::new("u1", Role::User, "Hello"),
            assistant,
        ],
        None,
        false,
        &providers,
        "openai-codex",
        &opts,
    );

    assert_eq!(shorter[1]["id"], "msg_asst-uuid-1234");
    assert_eq!(shorter[1]["id"], longer[2]["id"]);

    let long_id = stable_responses_message_id(&"x".repeat(120), 0);
    assert!(long_id.starts_with("msg_"));
    assert!(long_id.len() <= 64);
}

#[test]
fn tool_images_preserve_call_correlation_and_text_only_output() {
    use rushdino_common::models::{ToolCall, ToolImage};
    use serde_json::json;
    use std::sync::Arc;

    let id = "call-1|fc_1";
    let mut assistant = Message::new("assistant", Role::Assistant, "");
    assistant.tool_calls = Some(vec![ToolCall {
        id: id.into(),
        name: "read".into(),
        arguments: json!({}),
    }]);
    let mut image_result = Message::new(id, Role::Tool, "image metadata");
    image_result.tool_image = Some(ToolImage {
        data: Arc::from(&b"abc"[..]),
        mime_type: "image/png",
        width: 2,
        height: 3,
    });
    let plain = Message::new("call-2", Role::Tool, "plain result");
    let providers = HashSet::from(["openai-codex".to_owned()]);
    let result = convert_responses_messages(
        &[assistant, image_result, plain],
        None,
        false,
        &providers,
        "openai-codex",
        &ConvertResponsesMessagesOptions::default(),
    );
    assert_eq!(result[0]["call_id"], result[1]["call_id"]);
    assert_eq!(
        result[1]["output"],
        json!([
            {"type":"input_text", "text":"image metadata"},
            {"type":"input_image", "image_url":"data:image/png;base64,YWJj"}
        ])
    );
    assert_eq!(
        result[2],
        json!({"type":"function_call_output", "call_id":"call-2", "output":"plain result"})
    );
}

#[test]
fn user_message_attachments_emit_input_image_and_input_file() {
    use rushdino_common::models::{ToolImage, UserAttachment};
    use serde_json::json;
    use std::sync::Arc;

    let mut user = Message::new("u1", Role::User, "read these");
    user.attachments = vec![
        UserAttachment::Image(ToolImage {
            data: Arc::from(&b"img"[..]),
            mime_type: "image/png",
            width: 2,
            height: 2,
        }),
        UserAttachment::File {
            filename: "brief.pdf".into(),
            mime_type: "application/pdf",
            data: Arc::from(&b"pdf"[..]),
        },
    ];
    let result = convert_responses_messages(
        &[user],
        None,
        false,
        &HashSet::new(),
        "openai-codex",
        &ConvertResponsesMessagesOptions::default(),
    );
    assert_eq!(
        result[0],
        json!({
            "role": "user",
            "content": [
                {"type": "input_text", "text": "read these"},
                {"type": "input_image", "image_url": "data:image/png;base64,aW1n"},
                {"type": "input_file", "filename": "brief.pdf", "file_data": "data:application/pdf;base64,cGRm"}
            ]
        })
    );
}
