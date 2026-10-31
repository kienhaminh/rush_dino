//! Who reads a run's answer (ADR 0050). A Telegram group's members are other people, so a group
//! turn reads only that group's own history: its tool list holds `conversation_history` alone, and
//! as a second, cheap gate every tool that reads Memory, Knowledge or a Library refuses inside a
//! run marked shared, should one ever reach that run.
use std::future::Future;

use rushdino_common::AppError;

tokio::task_local! {
    static SHARED: ();
}

/// Runs `future` marked as read by other people when `shared` is true.
pub async fn within<F: Future>(shared: bool, future: F) -> F::Output {
    if shared {
        SHARED.scope((), future).await
    } else {
        future.await
    }
}

/// Whether the running turn's answer is read by other people.
pub fn is_shared() -> bool {
    SHARED.try_with(|_| ()).is_ok()
}

/// Refuses `tool` inside a shared run.
pub fn guard(tool: &str) -> Result<(), AppError> {
    if is_shared() {
        return Err(AppError::Validation(format!(
            "{tool} is not available here: other people read this conversation, so only its own \
             history may be recalled"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_marked_run_is_shared() {
        assert!(guard("memory_search").is_ok());
        assert!(within(false, async { guard("memory_search") })
            .await
            .is_ok());
        assert!(within(true, async { guard("memory_search") })
            .await
            .is_err());
    }
}
