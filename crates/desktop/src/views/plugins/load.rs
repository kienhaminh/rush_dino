//! Loads plugins into `AppState::plugins` and runs install / enable / remove actions.

use gpui::Context;

use crate::models::plugins::PluginsLoad;
use crate::state::AppState;

impl AppState {
    pub fn load_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.plugins.begin_load();
        self.plugins.error = None;
        cx.notify();

        self.spawn_tokio(
            cx,
            async move { api.list_plugins().await },
            move |s, result, _| {
                if !s.plugins.is_current(generation) {
                    return;
                }
                match result {
                    Ok(items) => {
                        s.plugins.items = PluginsLoad::Ready(items);
                        s.plugins.error = None;
                    }
                    Err(err) => {
                        if !matches!(s.plugins.items, PluginsLoad::Ready(_)) {
                            s.plugins.items = PluginsLoad::Failed(err.message);
                        } else {
                            s.plugins.error = Some(err.message);
                        }
                    }
                }
            },
        );
    }

    pub fn install_plugin(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.plugins.busy = Some(id.clone());
        self.plugins.error = None;
        cx.notify();

        self.spawn_tokio(
            cx,
            async move { api.install_plugin(&id).await },
            move |s, result, cx| {
                s.plugins.busy = None;
                match result {
                    Ok(_) => {
                        s.load_plugins(cx);
                        s.load_brain(cx);
                    }
                    Err(err) => {
                        s.plugins.error = Some(err.message);
                    }
                }
            },
        );
    }

    pub fn set_plugin_enabled(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.plugins.busy = Some(id.clone());
        self.plugins.error = None;
        cx.notify();

        self.spawn_tokio(
            cx,
            async move { api.update_plugin(&id, enabled).await },
            move |s, result, cx| {
                s.plugins.busy = None;
                match result {
                    Ok(_) => {
                        s.load_plugins(cx);
                        s.load_brain(cx);
                    }
                    Err(err) => {
                        s.plugins.error = Some(err.message);
                    }
                }
            },
        );
    }

    pub fn uninstall_plugin(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.plugins.busy = Some(id.clone());
        self.plugins.error = None;
        cx.notify();

        self.spawn_tokio(
            cx,
            async move { api.uninstall_plugin(&id).await },
            move |s, result, cx| {
                s.plugins.busy = None;
                match result {
                    Ok(_) => {
                        s.load_plugins(cx);
                        s.load_brain(cx);
                    }
                    Err(err) => {
                        s.plugins.error = Some(err.message);
                    }
                }
            },
        );
    }
}
