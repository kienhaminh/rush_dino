//! Loads Brain skills (`GET /api/skills`) into `AppState::brain`.

use gpui::Context;

use crate::models::Load;
use crate::state::AppState;

impl AppState {
    /// Lazily loads installed skills for the composer `/` picker if not yet loaded.
    pub fn ensure_skills(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.brain.skills, Load::Idle) {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.brain.skills = Load::Loading;
        self.spawn_tokio(
            cx,
            async move { api.brain_skills().await },
            move |s, result, _| {
                if let Ok(val) = &result
                    && let Some(identity) = s.server_identity()
                {
                    let cached = val.clone();
                    let rt = s.runtime().clone();
                    crate::client::cache::app::update_brain(&identity, rt.handle(), |cache| {
                        cache.skills = Some(cached);
                    });
                }
                s.brain.skills = std::mem::take(&mut s.brain.skills)
                    .keep_loaded(result.map_err(|err| err.message));
            },
        );
    }

    /// Loads installed skills; answers from an older load are dropped.
    pub fn load_brain(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.brain.begin_load();
        cx.notify();

        self.spawn_tokio(
            cx,
            async move { api.brain_skills().await },
            move |s, skills, _| {
                if !s.brain.is_current(generation) {
                    return;
                }
                if let Some(identity) = s.server_identity()
                    && let Ok(val) = &skills
                {
                    let cached_skills = val.clone();
                    let rt = s.runtime().clone();
                    crate::client::cache::app::update_brain(&identity, rt.handle(), |cache| {
                        cache.skills = Some(cached_skills);
                    });
                }
                s.brain.skills = std::mem::take(&mut s.brain.skills)
                    .keep_loaded(skills.map_err(|err| err.message));
            },
        );
    }
}
