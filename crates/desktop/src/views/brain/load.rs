//! Loads Brain sources into `AppState::brain` and runs operator Brain actions.

use gpui::Context;

use crate::models::brain::{BrainLoad, UndoState, proposal_error, undo_error};
use crate::state::AppState;

impl AppState {
    /// Loads records, pins, changelog, skills, proposals, health digest, SIM, agenda, and briefs;
    /// answers from an older load are dropped.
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
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_skills().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.skills = into_load(result);
                }
            },
        );
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_skill_proposals().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.skill_proposals = into_load(result);
                }
            },
        );
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_health().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.health = into_load(result);
                }
            },
        );
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_sim().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.sim = into_load(result);
                }
            },
        );
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { client.brain_agenda().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.agenda = into_load(result);
                }
            },
        );
        self.spawn_tokio(
            cx,
            async move { api.brain_research_briefs().await },
            move |s, result, _| {
                if s.brain.is_current(generation) {
                    s.brain.briefs = into_load(result);
                }
            },
        );
    }

    /// Applies an approved skill proposal to its installed `SKILL.md` and reloads Brain.
    pub fn apply_brain_skill_proposal(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            self.brain.proposal_action.insert(
                id,
                UndoState::Failed("The server is not connected yet.".to_owned()),
            );
            cx.notify();
            return;
        };
        if matches!(self.brain.proposal_action.get(&id), Some(UndoState::Pending)) {
            return;
        }
        self.brain
            .proposal_action
            .insert(id.clone(), UndoState::Pending);
        cx.notify();
        let req_id = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.apply_skill_proposal(&req_id).await },
            move |s, result, cx| match result {
                Ok(()) => {
                    s.brain.proposal_action.insert(id, UndoState::Done);
                    s.load_brain(cx);
                }
                Err(err) => {
                    let message = proposal_error(err.status_code, &err.message);
                    s.brain.proposal_action.insert(id, UndoState::Failed(message));
                }
            },
        );
    }

    /// Dismisses a skill proposal and reloads Brain.
    pub fn dismiss_brain_skill_proposal(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            self.brain.proposal_action.insert(
                id,
                UndoState::Failed("The server is not connected yet.".to_owned()),
            );
            cx.notify();
            return;
        };
        if matches!(self.brain.proposal_action.get(&id), Some(UndoState::Pending)) {
            return;
        }
        self.brain
            .proposal_action
            .insert(id.clone(), UndoState::Pending);
        cx.notify();
        let req_id = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.decide_skill_proposal(&req_id, "dismissed").await },
            move |s, result, cx| match result {
                Ok(()) => {
                    s.brain.proposal_action.insert(id, UndoState::Done);
                    s.load_brain(cx);
                }
                Err(err) => {
                    let message = proposal_error(err.status_code, &err.message);
                    s.brain.proposal_action.insert(id, UndoState::Failed(message));
                }
            },
        );
    }

    /// Dismisses a queued Learning Agenda item and reloads Brain.
    pub fn dismiss_brain_agenda(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            self.brain.agenda_action.insert(
                id,
                UndoState::Failed("The server is not connected yet.".to_owned()),
            );
            cx.notify();
            return;
        };
        if matches!(self.brain.agenda_action.get(&id), Some(UndoState::Pending)) {
            return;
        }
        self.brain
            .agenda_action
            .insert(id.clone(), UndoState::Pending);
        cx.notify();
        let req_id = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.dismiss_brain_agenda(&req_id).await },
            move |s, result, cx| match result {
                Ok(()) => {
                    s.brain.agenda_action.insert(id, UndoState::Done);
                    s.load_brain(cx);
                }
                Err(err) => {
                    s.brain
                        .agenda_action
                        .insert(id, UndoState::Failed(err.message));
                }
            },
        );
    }

    /// Queues a manual Learning Agenda item and reloads Brain.
    pub fn enqueue_brain_agenda(
        &mut self,
        target_scope: String,
        query: String,
        summary: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            self.brain.agenda_enqueue = Some(UndoState::Failed(
                "The server is not connected yet.".to_owned(),
            ));
            cx.notify();
            return;
        };
        if matches!(self.brain.agenda_enqueue, Some(UndoState::Pending)) {
            return;
        }
        let scope = target_scope.trim().to_owned();
        let query = query.trim().to_owned();
        let summary = summary.trim().to_owned();
        if scope.is_empty() || query.is_empty() || summary.is_empty() {
            self.brain.agenda_enqueue = Some(UndoState::Failed(
                "Scope, query, and summary are required.".to_owned(),
            ));
            cx.notify();
            return;
        }
        let gap_key = format!("manual:{}:{}", scope, uuid::Uuid::new_v4());
        self.brain.agenda_enqueue = Some(UndoState::Pending);
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.enqueue_brain_agenda(&gap_key, &scope, &query, &summary).await },
            move |s, result, cx| match result {
                Ok(_) => {
                    s.brain.agenda_enqueue = Some(UndoState::Done);
                    s.load_brain(cx);
                }
                Err(err) => {
                    s.brain.agenda_enqueue = Some(UndoState::Failed(err.message));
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
