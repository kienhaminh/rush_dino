use std::future::Future;

use crate::spend::Origin;

/// Why a provider call was made; recorded on every `llm_call` span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Chat,
    ToolLoop,
    WrapUp,
    Compaction,
    KgExtraction,
    WebFetch,
    WorkflowNode,
    Verifier,
    Delegation,
    AgentTurn,
    Cron,
    Inbox,
    TrialJudge,
    LearningReview,
    Drift,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::ToolLoop => "tool_loop",
            Self::WrapUp => "wrap_up",
            Self::Compaction => "compaction",
            Self::KgExtraction => "kg_extraction",
            Self::WebFetch => "web_fetch",
            Self::WorkflowNode => "workflow_node",
            Self::Verifier => "verifier",
            Self::Delegation => "delegation",
            Self::AgentTurn => "agent_turn",
            Self::Cron => "cron",
            Self::Inbox => "inbox",
            Self::TrialJudge => "trial_judge",
            Self::LearningReview => "learning_review",
            Self::Drift => "drift",
        }
    }

    /// False for side calls whose prompt is not the conversation's cached prefix.
    pub fn shares_prefix(self) -> bool {
        !matches!(
            self,
            Self::WrapUp
                | Self::Compaction
                | Self::KgExtraction
                | Self::WebFetch
                | Self::TrialJudge
                | Self::LearningReview
        )
    }

    fn of_origin(origin: Origin) -> Self {
        match origin {
            Origin::Delegation => Self::Delegation,
            Origin::Cron => Self::Cron,
            Origin::Inbox => Self::Inbox,
            Origin::WorkflowNode => Self::WorkflowNode,
            Origin::Interactive | Origin::Background | Origin::Experiment | Origin::Task => {
                Self::Chat
            }
            Origin::LearningReview => Self::LearningReview,
        }
    }
}

tokio::task_local! {
    static LOOP: Purpose;
}

/// Sets the purpose of the ReAct loop (or single call) running inside `future`.
pub async fn within<F: Future>(purpose: Purpose, future: F) -> F::Output {
    LOOP.scope(purpose, future).await
}

pub fn current() -> Option<Purpose> {
    LOOP.try_with(|purpose| *purpose).ok()
}

/// Purpose of a ReAct loop iteration: a chat's first call is `chat`, later ones `tool_loop`.
pub fn of_iteration(iteration: usize) -> Purpose {
    let purpose = current()
        .or_else(|| crate::spend::current().map(|scope| Purpose::of_origin(scope.origin())))
        .unwrap_or(Purpose::Chat);
    match purpose {
        Purpose::Chat if iteration > 0 => Purpose::ToolLoop,
        purpose => purpose,
    }
}
