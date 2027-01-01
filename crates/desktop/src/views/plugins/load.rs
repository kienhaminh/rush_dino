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

        let connection = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.list_plugins().await },
            move |s, result, cx| {
                if s.connection_generation != connection {
                    return;
                }
                if !s.plugins.is_current(generation) {
                    return;
                }
                match result {
                    Ok(items) => {
                        let could_browse = s.plugins.view_enabled("space");
                        s.plugins.items = PluginsLoad::Ready(items);
                        if !could_browse && s.plugins.view_enabled("space") {
                            s.refresh_spaces(cx);
                        }
                        if let Some(page) =
                            s.open_file_page.as_ref().and_then(|page| page.upgrade())
                            && !s.plugins.file_enabled(page.read(cx).editor_kind())
                        {
                            let page = page.downgrade();
                            cx.defer(move |cx| {
                                crate::views::file_page::detach_or_close_open_page(
                                    page,
                                    "The editor was disabled. Save a copy or close this page.",
                                    cx,
                                );
                            });
                        }
                        cx.set_menus(crate::platform::menu::app_menus(&s.plugins));
                        if !s.plugins.section_enabled(s.active_section) && !s.file_host_active() {
                            s.navigate(crate::state::NavSection::Chat, cx);
                        }
                        if !s.plugins.view_enabled("browser") {
                            s.browser_pending_url = None;
                            s.close_browser(cx);
                        }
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

        let connection = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.install_plugin(&id).await },
            move |s, result, cx| {
                if s.connection_generation != connection {
                    return;
                }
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

    fn protect_open_draft(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(page) = self.open_file_page.as_ref().and_then(|page| page.upgrade()) else {
            return false;
        };
        let file = page.read(cx);
        if !file.unsaved(cx) {
            return false;
        }
        let mut next = self.plugins.clone();
        if let PluginsLoad::Ready(items) = &mut next.items
            && let Some(plugin) = items.iter_mut().find(|item| item.id == id)
        {
            plugin.enabled = false;
            if self.plugins.file_enabled(file.editor_kind())
                && !next.file_enabled(file.editor_kind())
            {
                self.plugins.error =
                    Some("Save or close the open file before disabling its editor.".into());
                cx.notify();
                return true;
            }
        }
        false
    }

    pub fn set_plugin_enabled(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if !enabled && self.protect_open_draft(&id, cx) {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.plugins.busy = Some(id.clone());
        self.plugins.error = None;
        cx.notify();

        let connection = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.update_plugin(&id, enabled).await },
            move |s, result, cx| {
                if s.connection_generation != connection {
                    return;
                }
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
        if self.protect_open_draft(&id, cx) {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.plugins.busy = Some(id.clone());
        self.plugins.error = None;
        cx.notify();

        let connection = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.uninstall_plugin(&id).await },
            move |s, result, cx| {
                if s.connection_generation != connection {
                    return;
                }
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
