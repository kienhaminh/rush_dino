//! Bidirectional WSS/RPC wire protocol shared between the Cloud Server's
//! `ClientGateway` and the Local Client's `ConnectionManager`.

pub mod computer_use;
pub mod connect_code;
pub mod server_address;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;

/// Reserved field in `ToolResult.output` carrying an encoded image from a local device tool.
/// The server extracts this payload into the model's transient image slot and strips it from text.
pub const TOOL_IMAGE_FIELD: &str = "__rushdino_tool_image";

/// Bounded, encoded image returned by a local device visual tool (such as `view_image`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodedToolImage {
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub data_base64: String,
}

/// Tool metadata advertised by a Local Client during handshake or catalog updates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default)]
    pub concurrency_safe: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

/// Lightweight metadata for a skill installed on a connected Local Client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSkillSummary {
    pub name: String,
    pub description: String,
}

/// Initial device declaration sent by a Local Client immediately after opening the WebSocket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientHello {
    pub protocol_version: u32,
    pub device_id: String,
    pub device_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub tools: Vec<RemoteToolSpec>,
    #[serde(default)]
    pub skills: Vec<RemoteSkillSummary>,
}

/// Live device entry advertised to the server during the handshake.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDescriptor {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub arch: String,
    pub capabilities: Vec<String>,
    pub tools: Vec<RemoteToolSpec>,
    #[serde(default)]
    pub skills: Vec<RemoteSkillSummary>,
    pub connected_at_unix: u64,
}

/// Bidirectional RPC messages exchanged over `/api/ws/client-gateway`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RpcMessage {
    Hello(ClientHello),
    HelloAck {
        protocol_version: u32,
        accepted: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    ToolInvoke {
        request_id: String,
        tool_name: String,
        arguments: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    ToolResult {
        request_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    ToolCancel {
        request_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    SkillRead {
        request_id: String,
        name: String,
    },
    SkillReadResult {
        request_id: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

/// Numbered text shared by server and local file reads, before any revision header.
pub fn file_page(text: &str, offset: usize, limit: usize) -> String {
    use std::fmt::Write as _;

    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "[empty file]".to_owned();
    }
    if offset >= total {
        return format!("[file has {total} lines, offset {offset} is past the end]");
    }
    let end = offset.saturating_add(limit).min(total);
    let width = end.to_string().len();
    let mut out = String::new();
    for (index, line) in lines[offset..end].iter().enumerate() {
        let _ = writeln!(out, "{:>width$}\t{line}", offset + index + 1);
    }
    if end < total {
        let _ = write!(
            out,
            "\n[lines {}-{end} of {total} total; continue with offset {end}]",
            offset + 1
        );
    } else if offset > 0 {
        let _ = write!(out, "\n[lines {}-{end} of {total} total]", offset + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_pages_preserve_line_numbers_and_continuation_offsets() {
        assert_eq!(file_page("", 0, 1), "[empty file]");
        let text = "a\r\nb\nc\n";
        assert_eq!(
            file_page(text, 0, 2),
            "1\ta\n2\tb\n\n[lines 1-2 of 3 total; continue with offset 2]"
        );
        assert_eq!(
            file_page(text, 2, usize::MAX),
            "3\tc\n\n[lines 3-3 of 3 total]"
        );
        assert_eq!(
            file_page(text, 3, 1),
            "[file has 3 lines, offset 3 is past the end]"
        );
    }

    #[test]
    fn rpc_messages_and_device_descriptor_round_trip_json() {
        let spec = RemoteToolSpec {
            name: "read".into(),
            description: "Read a local file".into(),
            parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            category: Some("files".into()),
            concurrency_safe: true,
            timeout_secs: Some(30),
        };
        let skill = RemoteSkillSummary {
            name: "demo-skill".into(),
            description: "Demo local skill".into(),
        };
        let descriptor = DeviceDescriptor {
            device_id: "desktop-1".into(),
            device_name: "My MacBook".into(),
            platform: "macos".into(),
            arch: "aarch64".into(),
            capabilities: vec!["fs".into(), "shell".into()],
            tools: vec![spec.clone()],
            skills: vec![skill.clone()],
            connected_at_unix: 1_700_000_000,
        };
        let desc_json = serde_json::to_string(&descriptor).expect("serialize descriptor");
        let desc_decoded: DeviceDescriptor =
            serde_json::from_str(&desc_json).expect("deserialize descriptor");
        assert_eq!(descriptor, desc_decoded);

        let messages = vec![
            RpcMessage::Hello(ClientHello {
                protocol_version: PROTOCOL_VERSION,
                device_id: "desktop-1".into(),
                device_name: "My MacBook".into(),
                platform: "macos".into(),
                arch: "aarch64".into(),
                capabilities: vec!["fs".into(), "shell".into()],
                tools: vec![spec],
                skills: vec![skill],
            }),
            RpcMessage::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                accepted: true,
                error: None,
            },
            RpcMessage::ToolInvoke {
                request_id: "req-1".into(),
                tool_name: "read".into(),
                arguments: json!({"path": "~/notes.txt"}),
                timeout_ms: Some(5000),
            },
            RpcMessage::ToolResult {
                request_id: "req-1".into(),
                ok: true,
                output: Some(json!("1\thello\n")),
                error: None,
            },
            RpcMessage::ToolCancel {
                request_id: "req-1".into(),
                reason: Some("timed out".into()),
            },
            RpcMessage::SkillRead {
                request_id: "sk-1".into(),
                name: "demo-skill".into(),
            },
            RpcMessage::SkillReadResult {
                request_id: "sk-1".into(),
                ok: true,
                content: Some("---\nname: demo-skill\ndescription: Demo\n---\nBody".into()),
                path: Some("/Users/me/.rushdino/skills/demo-skill/SKILL.md".into()),
                error: None,
            },
        ];

        for msg in messages {
            let encoded = serde_json::to_string(&msg).expect("serialize");
            let decoded: RpcMessage = serde_json::from_str(&encoded).expect("deserialize");
            assert_eq!(msg, decoded);
        }

        let image = EncodedToolImage {
            mime_type: "image/png".into(),
            width: 320,
            height: 180,
            data_base64: "iVBORw0KGgo=".into(),
        };
        let encoded = serde_json::to_string(&image).expect("serialize image");
        let decoded: EncodedToolImage = serde_json::from_str(&encoded).expect("deserialize image");
        assert_eq!(image, decoded);
        assert_eq!(TOOL_IMAGE_FIELD, "__rushdino_tool_image");
    }
}
