use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const PROTOCOL_VERSION: u32 = 1;

/// Version-1 invocation. Caller identity, role and grants come from the
/// transport or broker, never from these fields.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandRequest {
    pub protocol_version: u32,
    pub command_id: String,
    pub contract_version: u32,
    pub request_id: String,
    #[serde(default = "empty_object")]
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

impl CommandRequest {
    /// SHA-256 over the canonical command identity, version, task and
    /// arguments; the request ID is excluded.
    pub fn payload_digest(&self) -> String {
        let canonical = json!({
            "commandId": self.command_id,
            "contractVersion": self.contract_version,
            "taskId": self.task_id,
            "arguments": self.arguments,
        });
        format!("{:x}", Sha256::digest(canonical.to_string().as_bytes()))
    }
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommandStatus {
    Succeeded,
    Accepted,
    AwaitingApproval,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    CorrectInput,
    InspectState,
    RequestPermission,
    Wait,
    ReturnToReasoning,
    Stop,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidArguments,
    UnsupportedProtocolVersion,
    UnsupportedContractVersion,
    UnknownCommand,
    UnknownScope,
    CommandUnavailable,
    PayloadTooLarge,
    Unauthenticated,
    CapabilityDenied,
    CursorExpired,
    TaskNotFound,
    TaskInactive,
    TaskActive,
    ProjectMismatch,
    RequestConflict,
    ReceiptNotFound,
    NotFound,
    Expired,
    LimitExceeded,
    BudgetExceeded,
    ExecutionFailed,
    SandboxUnavailable,
    TransportUnavailable,
    PathDenied,
    ContentConflict,
    AmbiguousMatch,
    InvalidEncoding,
    OutputLimit,
    UnsupportedSnapshot,
    SessionClosed,
    Halted,
    ApprovalStale,
    ExecutionStale,
    EvidenceInsufficient,
    VersionConflict,
}

impl ErrorCode {
    pub fn http_status(self) -> u16 {
        match self {
            Self::InvalidArguments
            | Self::UnsupportedProtocolVersion
            | Self::UnsupportedContractVersion => 400,
            Self::Unauthenticated => 401,
            Self::CapabilityDenied | Self::ProjectMismatch => 403,
            Self::UnknownCommand
            | Self::UnknownScope
            | Self::CommandUnavailable
            | Self::TaskNotFound
            | Self::ReceiptNotFound
            | Self::NotFound
            | Self::Expired => 404,
            Self::CursorExpired
            | Self::TaskInactive
            | Self::TaskActive
            | Self::RequestConflict
            | Self::LimitExceeded
            | Self::BudgetExceeded
            | Self::Halted => 409,
            Self::PayloadTooLarge => 413,
            Self::ExecutionFailed => 500,
            Self::TransportUnavailable => 502,
            Self::SandboxUnavailable => 503,
            Self::PathDenied => 403,
            Self::ContentConflict => 409,
            Self::AmbiguousMatch | Self::InvalidEncoding => 400,
            Self::OutputLimit => 413,
            Self::UnsupportedSnapshot
            | Self::SessionClosed
            | Self::ApprovalStale
            | Self::ExecutionStale
            | Self::EvidenceInsufficient
            | Self::VersionConflict => 409,
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Self::InvalidArguments
            | Self::UnsupportedProtocolVersion
            | Self::UnsupportedContractVersion
            | Self::UnknownCommand
            | Self::UnknownScope
            | Self::CommandUnavailable
            | Self::PayloadTooLarge => 2,
            Self::Unauthenticated | Self::CapabilityDenied | Self::ProjectMismatch => 3,
            Self::CursorExpired
            | Self::TaskNotFound
            | Self::TaskInactive
            | Self::TaskActive
            | Self::RequestConflict
            | Self::ReceiptNotFound
            | Self::NotFound
            | Self::Expired
            | Self::LimitExceeded
            | Self::BudgetExceeded
            | Self::Halted => 4,
            Self::ExecutionFailed => 5,
            Self::SandboxUnavailable | Self::TransportUnavailable => 7,
            Self::PathDenied => 3,
            Self::ContentConflict
            | Self::UnsupportedSnapshot
            | Self::SessionClosed
            | Self::ApprovalStale
            | Self::ExecutionStale
            | Self::EvidenceInsufficient
            | Self::VersionConflict => 4,
            Self::AmbiguousMatch | Self::InvalidEncoding | Self::OutputLimit => 2,
        }
    }

    pub fn recovery(self) -> Recovery {
        match self {
            Self::InvalidArguments
            | Self::UnsupportedProtocolVersion
            | Self::UnsupportedContractVersion
            | Self::UnknownCommand
            | Self::UnknownScope
            | Self::PayloadTooLarge => Recovery::CorrectInput,
            Self::Unauthenticated | Self::CapabilityDenied | Self::ProjectMismatch => {
                Recovery::RequestPermission
            }
            Self::CursorExpired
            | Self::TaskNotFound
            | Self::RequestConflict
            | Self::ReceiptNotFound
            | Self::NotFound
            | Self::Expired
            | Self::ExecutionFailed => Recovery::InspectState,
            Self::TaskActive => Recovery::ReturnToReasoning,
            Self::TaskInactive | Self::LimitExceeded | Self::BudgetExceeded => Recovery::Stop,
            Self::CommandUnavailable | Self::SandboxUnavailable => Recovery::ReturnToReasoning,
            Self::TransportUnavailable | Self::Halted => Recovery::Wait,
            Self::PathDenied => Recovery::RequestPermission,
            Self::ContentConflict
            | Self::UnsupportedSnapshot
            | Self::SessionClosed
            | Self::ApprovalStale
            | Self::ExecutionStale
            | Self::EvidenceInsufficient
            | Self::VersionConflict => Recovery::InspectState,
            Self::AmbiguousMatch | Self::InvalidEncoding | Self::OutputLimit => {
                Recovery::CorrectInput
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
    pub details: Value,
    pub recovery: Recovery,
}

impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        let mut message: String = message.into();
        if message.len() > 512 {
            let cut = (0..=512).rev().find(|i| message.is_char_boundary(*i));
            message.truncate(cut.unwrap_or(0));
        }
        Self {
            code,
            message,
            details: empty_object(),
            recovery: code.recovery(),
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArguments, message)
    }
}

/// The canonical result every adapter returns.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommandResult {
    pub protocol_version: u32,
    pub command_id: Option<String>,
    pub contract_version: Option<u32>,
    pub request_id: Option<String>,
    pub invocation_id: Option<String>,
    pub execution_id: Option<String>,
    pub status: CommandStatus,
    pub data: Value,
    pub error: Option<CommandError>,
    pub artifacts: Vec<Value>,
    pub operation_outcomes: Vec<Value>,
    pub truncated: bool,
    pub replayed: bool,
    pub event_cursor: Option<String>,
    pub trace: Option<Value>,
}

impl CommandResult {
    fn base(
        command_id: Option<String>,
        contract_version: Option<u32>,
        request_id: Option<String>,
    ) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            command_id,
            contract_version,
            request_id,
            invocation_id: None,
            execution_id: None,
            status: CommandStatus::Succeeded,
            data: Value::Null,
            error: None,
            artifacts: Vec::new(),
            operation_outcomes: Vec::new(),
            truncated: false,
            replayed: false,
            event_cursor: None,
            trace: None,
        }
    }

    pub fn succeeded(request: &CommandRequest, data: Value) -> Self {
        Self {
            data,
            ..Self::base(
                Some(request.command_id.clone()),
                Some(request.contract_version),
                Some(request.request_id.clone()),
            )
        }
    }

    /// A failure for a request that may not have parsed; fields that could be
    /// identified are kept.
    pub fn failed(
        command_id: Option<String>,
        contract_version: Option<u32>,
        request_id: Option<String>,
        error: CommandError,
    ) -> Self {
        let status = if error.code == ErrorCode::TransportUnavailable {
            CommandStatus::Unknown
        } else {
            CommandStatus::Failed
        };
        Self {
            status,
            error: Some(error),
            ..Self::base(command_id, contract_version, request_id)
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self.status {
            CommandStatus::Succeeded => 0,
            CommandStatus::Accepted | CommandStatus::AwaitingApproval => 6,
            CommandStatus::Unknown => 7,
            CommandStatus::Failed => self
                .error
                .as_ref()
                .map(|error| error.code.exit_code())
                .unwrap_or(5),
        }
    }

    pub fn http_status(&self) -> u16 {
        match (&self.status, &self.error) {
            (CommandStatus::Succeeded, _) => 200,
            (CommandStatus::Accepted | CommandStatus::AwaitingApproval, _) => 202,
            (_, Some(error)) => error.code.http_status(),
            _ => 500,
        }
    }
}
