//! Loads Brain's four sources into `AppState::brain` and runs the operator's Undo.

use gpui::Context;

use crate::models::brain::{BrainLoad, UndoState, undo_error};
use crate::state::AppState;

impl AppState {
    /// Loads records, pins, changelog and skills; each lands on its own, and an answer from an
    /// older load (one an undo restarted) is dropped.
    pub fn load_brain(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.brain.begin_load();
        cx.notify();

        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_records().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.records = into_load(result);
                }
            },
        );
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_pins().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.pins = into_load(result);
                }
            },
        );
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_changes().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.changes = into_load(result);
                }
            },
        );
        self.spawn_tokio(
            cx,
            async move { api.brain_skills().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.skills = into_load(result);
                }
            },
        );
    }

    /// Undoes one change for `reason`, then reloads so the lists show the restored state.
    pub fn undo_brain_change(
        &mut self,
        change_id: String,
        reason: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            self.brain.undo.insert(
                change_id,
                UndoState::Failed("The server is not connected yet.".to_owned()),
            );
            cx.notify();
            return;
        };
        if matches!(self.brain.undo.get(&change_id), Some(UndoState::Pending)) {
            return;
        }
        self.brain
            .undo
            .insert(change_id.clone(), UndoState::Pending);
        cx.notify();
        let id = change_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.undo_brain_change(&id, reason).await },
            move |s, result, cx| match result {
                Ok(()) => {
                    s.brain.undo.insert(change_id, UndoState::Done);
                    s.load_brain(cx);
                }
                Err(err) => {
                    let message = undo_error(err.status_code, &err.message);
                    s.brain.undo.insert(change_id, UndoState::Failed(message));
                }
            },
        );
    }
}

fn into_load<T>(result: Result<T, crate::client::ApiError>) -> BrainLoad<T> {
    match result {
        Ok(value) => BrainLoad::Ready(value),
        Err(err) => BrainLoad::Failed(err.message),
    }
}
