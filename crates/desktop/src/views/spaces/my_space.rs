//! My Space is a managed folder, independent of any folders the operator linked or named.
use super::*;
use crate::models::spaces::FolderSpace;
use gpui_component::button::Button;
const PERSONAL_ID: &str = FolderSpace::PERSONAL_ID;

#[derive(Clone, Copy)]
pub(super) enum HomeAction {
    Folder,
    Template(NewFileKind),
    Upload,
    Link,
}

impl SpacesView {
    pub(super) fn home_menu(&self, button: Button, cx: &Context<Self>) -> AnyElement {
        use HomeAction::*;
        let entity = cx.entity().downgrade();
        button
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, icon: KitIcon, action: HomeAction| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, window, cx| {
                            let _ = entity
                                .update(cx, |view, cx| view.start_home_action(action, window, cx));
                        })
                };
                menu.min_w(px(220.0))
                    .item(item("New folder", KitIcon::FolderPlus, Folder))
                    .item(item(
                        "New document",
                        KitIcon::FileText,
                        Template(NewFileKind::Doc),
                    ))
                    .item(item(
                        "New canvas",
                        KitIcon::PanelsTopLeft,
                        Template(NewFileKind::Canvas),
                    ))
                    .item(item(
                        "New video project",
                        KitIcon::Play,
                        Template(NewFileKind::Video),
                    ))
                    .separator()
                    .item(item("Upload files…", KitIcon::Upload, Upload))
                    .item(item("Link existing folder…", KitIcon::FolderSymlink, Link))
            })
            .into_any_element()
    }

    pub(super) fn create_here(
        &mut self,
        action: HomeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_state.read(cx).spaces.selected.is_none() {
            self.start_home_action(action, window, cx);
        } else {
            self.apply_action(action, window, cx);
        }
    }

    fn apply_action(&mut self, action: HomeAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            HomeAction::Folder => self.start_new_folder(window, cx),
            HomeAction::Template(kind) => self.new_file(kind, cx),
            HomeAction::Upload => self.upload(window, cx),
            HomeAction::Link => self.add_space(window, cx),
        }
    }

    fn start_home_action(
        &mut self,
        action: HomeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.opening_home {
            return;
        }
        if matches!(action, HomeAction::Link) {
            self.add_space(window, cx);
            return;
        }
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.library_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.show_overview(cx);
        let state = self.app_state.read(cx);
        if state.spaces.current_folder().is_some()
            && state
                .spaces
                .trees
                .get(PERSONAL_ID)
                .and_then(Load::ready)
                .is_some()
        {
            self.apply_action(action, window, cx);
            return;
        }
        let Some(api) = state.api.clone() else { return };
        self.opening_home = true;
        let client = api.clone();
        let task = state.runtime().spawn(async move {
            let space = client.personal_space().await?;
            if !space.is_personal() {
                return Err(crate::client::ApiError::new(
                    "Invalid My Space folder.",
                    None,
                    None,
                ));
            }
            let tree = client.space_tree(&space.id).await?;
            Ok((space, tree))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.opening_home = false;
                cx.notify();
                let ready = view.app_state.update(cx, |state, cx| {
                    if !state
                        .api
                        .as_ref()
                        .is_some_and(|current| std::sync::Arc::ptr_eq(current, &api))
                        || state.spaces.selected.is_some()
                        || state.active_section != NavSection::Spaces
                    {
                        return false;
                    }
                    match result {
                        Ok(Ok((space, tree))) => {
                            state.spaces.list.retain(|s| s.id != PERSONAL_ID);
                            state.spaces.list.push(space);
                            state.spaces.loaded = true;
                            state
                                .spaces
                                .trees
                                .insert(PERSONAL_ID.into(), Load::Ready(tree));
                            state.refresh_space_activity(cx);
                            cx.notify();
                            return true;
                        }
                        Ok(Err(err)) if matches!(err.status_code, Some(404 | 405)) => {
                            state.spaces.action_error =
                                Some("Update the server to use My Space.".into())
                        }
                        Ok(Err(err)) => state.spaces.action_error = Some(err.message),
                        Err(_) => {
                            state.spaces.action_error =
                                Some("Could not open My Space. Try again.".into())
                        }
                    }
                    cx.notify();
                    false
                });
                if ready {
                    view.apply_action(action, window, cx);
                }
            });
        })
        .detach();
    }
}
