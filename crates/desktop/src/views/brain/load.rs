//! Loads Brain sources into `AppState::brain` and runs operator Brain actions.

use gpui::Context;

use crate::models::brain::{BrainLoad, UndoState, undo_error};
use crate::state::AppState;

impl AppState {
    /// Loads records, collisions, pins, changelog, and skills; answers from an older load are dropped.
    pub fn load_brain(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.brain.begin_load();
        cx.notify();

        self.spawn_tokio(
            cx,
            async move {
                tokio::join!(
                    api.brain_records(),
                    api.brain_collisions(),
                    api.brain_pins(),
                    api.brain_changes(),
                    api.brain_skills(),
                )
            },
            move |s, (records, collisions, pins, changes, skills), _| {
                if !s.brain.is_current(generation) {
                    return;
                }
                if let Some(identity) = s.server_identity() {
                    let cached_records = records.as_ref().ok().cloned();
                    let cached_collisions = collisions.as_ref().ok().cloned();
                    let cached_pins = pins.as_ref().ok().cloned();
                    let cached_changes = changes.as_ref().ok().cloned();
                    let cached_skills = skills.as_ref().ok().cloned();
                    if cached_records.is_some()
                        || cached_collisions.is_some()
                        || cached_pins.is_some()
                        || cached_changes.is_some()
                        || cached_skills.is_some()
                    {
                        let rt = s.runtime().clone();
                        crate::client::app_cache::update_brain(&identity, rt.handle(), |cache| {
                            if let Some(val) = cached_records {
                                cache.records = Some(val);
                            }
                            if let Some(val) = cached_collisions {
                                cache.collisions = Some(val);
                            }
                            if let Some(val) = cached_pins {
                                cache.pins = Some(val);
                            }
                            if let Some(val) = cached_changes {
                                cache.changes = Some(val);
                            }
                            if let Some(val) = cached_skills {
                                cache.skills = Some(val);
                            }
                        });
                    }
                }
                s.brain.records = keep_loaded(std::mem::take(&mut s.brain.records), records);
                s.brain.collisions =
                    keep_loaded(std::mem::take(&mut s.brain.collisions), collisions);
                s.brain.pins = keep_loaded(std::mem::take(&mut s.brain.pins), pins);
                s.brain.changes = keep_loaded(std::mem::take(&mut s.brain.changes), changes);
                s.brain.skills = keep_loaded(std::mem::take(&mut s.brain.skills), skills);
            },
        );
    }

    /// Resolves an unresolved near-collision entry and reloads Brain.
    pub fn resolve_brain_collision(
        &mut self,
        change_id: String,
        resolution: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            self.brain.collision_action.insert(
                change_id,
                UndoState::Failed("The server is not connected yet.".to_owned()),
            );
            cx.notify();
            return;
        };
        if matches!(
            self.brain.collision_action.get(&change_id),
            Some(UndoState::Pending)
        ) {
            return;
        }
        self.brain
            .collision_action
            .insert(change_id.clone(), UndoState::Pending);
        cx.notify();
        let req_id = change_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.resolve_brain_collision(&req_id, resolution).await },
            move |s, result, cx| match result {
                Ok(()) => {
                    if let BrainLoad::Ready(items) = &mut s.brain.collisions {
                        items.retain(|col| col.change_id != change_id);
                    }
                    s.brain.collision_action.insert(change_id, UndoState::Done);
                    s.load_brain(cx);
                }
                Err(err) => {
                    s.brain
                        .collision_action
                        .insert(change_id, UndoState::Failed(err.message));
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

fn keep_loaded<T>(
    previous: BrainLoad<T>,
    result: Result<T, crate::client::ApiError>,
) -> BrainLoad<T> {
    match (previous, result) {
        (_, Ok(value)) => BrainLoad::Ready(value),
        (BrainLoad::Ready(value), Err(_)) => BrainLoad::Ready(value),
        (_, Err(err)) => BrainLoad::Failed(err.message),
    }
}
