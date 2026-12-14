//! Bidirectional WSS/RPC wire protocol shared between the Cloud Server's
//! `ClientGateway` and the Local Client's `ConnectionManager`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;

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
}

/// Live device entry maintained in the server/agent `ConnectedDeviceRegistry`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDescriptor {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub arch: String,
    pub capabilities: Vec<String>,
    pub tools: Vec<RemoteToolSpec>,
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
    ToolsUpdated {
        tools: Vec<RemoteToolSpec>,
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
    Ping {
        ts: u64,
    },
    Pong {
        ts: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        let descriptor = DeviceDescriptor {
            device_id: "desktop-1".into(),
            device_name: "My MacBook".into(),
            platform: "macos".into(),
            arch: "aarch64".into(),
            capabilities: vec!["fs".into(), "shell".into()],
            tools: vec![spec.clone()],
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
            }),
            RpcMessage::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                accepted: true,
                error: None,
            },
            RpcMessage::ToolsUpdated { tools: vec![] },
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
            RpcMessage::Ping { ts: 12345 },
            RpcMessage::Pong { ts: 12345 },
        ];

        for msg in messages {
            let encoded = serde_json::to_string(&msg).expect("serialize");
            let decoded: RpcMessage = serde_json::from_str(&encoded).expect("deserialize");
            assert_eq!(msg, decoded);
        }
    }
}
