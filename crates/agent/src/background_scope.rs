//! The tools a general background session may call, fixed by the kind of UI
//! action that started it. Each kind reads RushDino through the `rushdino` CLI in `bash`
//! (ADR 0013, 0045).
use rushdino_common::{AppError, Result};

use crate::tool_registry::SessionToolContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundKind {
    MachineReview,
    DiskReview,
    AutomationInvestigation,
}

const MACHINE_REVIEW_TOOLS: &[&str] = &["bash", "read"];
const DISK_REVIEW_TOOLS: &[&str] = &["bash", "read"];
const AUTOMATION_INVESTIGATION_TOOLS: &[&str] = &["bash", "read"];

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

    /// Main's tools narrowed to this kind's list, without external tools.
    pub(crate) fn tooling(self, main: &SessionToolContext) -> SessionToolContext {
        main.restricted_to(self.tools()).inherit_tool_metrics(main)
    }
}
