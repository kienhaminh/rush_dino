use std::future::Future;

/// Why a provider call was made; recorded on every `llm_call` span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Chat,
    ToolLoop,
    Compaction,
    WebFetch,
    Delegation,
    Inbox,
    Heartbeat,
    BotAdmin,
    Dreaming,
    /// Whether one event meets an event trigger's plain-words condition.
    TriggerCheck,
    /// Who in a group should act on a message.
    GroupHearing,
    /// A question a page of My Space asks.
    Page,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::ToolLoop => "tool_loop",
            Self::Compaction => "compaction",
            Self::WebFetch => "web_fetch",
            Self::Delegation => "delegation",
            Self::Inbox => "inbox",
            Self::Heartbeat => "heartbeat",
            Self::BotAdmin => "bot_admin",
            Self::Dreaming => "dreaming",
            Self::TriggerCheck => "trigger_check",
            Self::GroupHearing => "group_hearing",
            Self::Page => "page",
        }
    }

    /// False for side calls whose prompt is not the conversation's cached prefix.
    pub fn shares_prefix(self) -> bool {
        !matches!(
            self,
            Self::Compaction
                | Self::WebFetch
                | Self::Dreaming
                | Self::Heartbeat
                | Self::BotAdmin
                | Self::TriggerCheck
                | Self::GroupHearing
                | Self::Page
        )
    }
}

tokio::task_local! {
    static LOOP: Purpose;
}

/// Sets the purpose of the ReAct loop (or single call) running inside `future`.
pub fn within<F: Future>(purpose: Purpose, future: F) -> impl Future<Output = F::Output> {
    LOOP.scope(purpose, future)
}

pub fn current() -> Option<Purpose> {
    LOOP.try_with(|purpose| *purpose).ok()
}

/// Purpose of a ReAct loop iteration: a chat's first call is `chat`, later ones `tool_loop`.
pub fn of_iteration(iteration: usize) -> Purpose {
    let purpose = current().unwrap_or(Purpose::Chat);
    match purpose {
        Purpose::Chat if iteration > 0 => Purpose::ToolLoop,
        purpose => purpose,
    }
}
