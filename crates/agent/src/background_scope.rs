//! The tools a general background session may call, fixed by the kind of UI
//! action that started it.
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::tool_registry::{SessionToolContext, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundKind {
    MachineReview,
    DiskReview,
    AutomationInvestigation,
}

const MACHINE_REVIEW_TOOLS: &[&str] = &["command"];
const DISK_REVIEW_TOOLS: &[&str] = &["command"];
const AUTOMATION_INVESTIGATION_TOOLS: &[&str] = &["cron_list", "cron_manage"];

const _: () = {
    let mut at = 0;
    while at < BackgroundKind::ALL.len() {
        assert!(!BackgroundKind::ALL[at].tools().is_empty());
        at += 1;
    }
};

impl BackgroundKind {
    pub const ALL: [Self; 3] = [
        Self::MachineReview,
        Self::DiskReview,
        Self::AutomationInvestigation,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MachineReview => "machine_review",
            Self::DiskReview => "disk_review",
            Self::AutomationInvestigation => "automation_investigation",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == value)
            .ok_or_else(|| {
                let kinds: Vec<_> = Self::ALL.iter().map(|kind| kind.as_str()).collect();
                AppError::Validation(format!(
                    "unknown background action kind `{value}`; expected one of {}",
                    kinds.join(", ")
                ))
            })
    }

    /// The built-in tools a session of this kind may call.
    pub const fn tools(self) -> &'static [&'static str] {
        match self {
            Self::MachineReview => MACHINE_REVIEW_TOOLS,
            Self::DiskReview => DISK_REVIEW_TOOLS,
            Self::AutomationInvestigation => AUTOMATION_INVESTIGATION_TOOLS,
        }
    }

    /// Main's tools narrowed to this kind's list, without discovery or
    /// external tools; `cron_manage` stays read-only.
    pub(crate) fn tooling(self, main: &SessionToolContext) -> SessionToolContext {
        let tools = main
            .pool_tools()
            .iter()
            .map(|tool| match tool.name() {
                "cron_manage" => Arc::new(ReadOnlyCronManage(tool.clone())) as Arc<dyn Tool>,
                _ => tool.clone(),
            })
            .collect();
        SessionToolContext::new(tools)
            .restricted_to(self.tools())
            .inherit_tool_metrics(main)
    }
}

struct ReadOnlyCronManage(Arc<dyn Tool>);

#[async_trait]
impl Tool for ReadOnlyCronManage {
    fn name(&self) -> &str {
        "cron_manage"
    }

    fn description(&self) -> &str {
        "Read one cron job and its recent runs with their outcome and error. Only action get is available."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["get"]},
                "jobId": {"type": "string", "description": "Cron job ID"}
            },
            "required": ["action", "jobId"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        if args.get("action").and_then(Value::as_str) != Some("get") {
            return Err(AppError::Validation(
                "this session may only read automations: action must be get".to_owned(),
            ));
        }
        self.0.execute(args).await
    }
}
