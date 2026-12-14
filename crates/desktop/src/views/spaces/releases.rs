use super::*;
use crate::theme::TypeScale as _;

impl AppState {
    pub(super) fn load_releases(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.spaces.releases.insert(id.clone(), Load::Loading);
        let space = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.knowledge_release_history(&id).await },
            move |state, result, cx| {
                state.spaces.releases.insert(
                    space,
                    match result {
                        Ok(history) => Load::Ready(history),
                        Err(e) => Load::Failed(e.message),
                    },
                );
                cx.notify();
            },
        );
    }

    fn select_release(
        &mut self,
        id: String,
        expected: Option<String>,
        next: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        let space = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.select_knowledge_release(&id, expected, next).await },
            move |state, result, cx| {
                state.spaces.action_error = result.err().map(|e| e.message);
                state.load_releases(space, cx);
            },
        );
    }
}

impl SpacesView {
    pub(super) fn render_releases(
        &self,
        space: &str,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let history = match state.spaces.releases.get(space) {
            Some(Load::Ready(history)) => history,
            Some(Load::Failed(e)) => return note(e, rush.danger),
            _ => {
                return crate::theme::loading_line("Loading releases…", &rush)
                    .py_2()
                    .into_any_element();
            }
        };
        if history.items.is_empty() {
            return note(
                "Export a bundle to create the first release.",
                rush.text_subtle,
            );
        }
        let select = |next: Option<String>, label: &'static str| {
            let expected = history.active.clone();
            let id = space.to_owned();
            let app = self.app_state.clone();
            secondary_button(SharedString::from(format!(
                "select-release-{}",
                next.as_deref().unwrap_or("working")
            )))
            .label(label)
            .on_click(move |_, _, cx| {
                app.update(cx, |state, cx| {
                    state.select_release(id.clone(), expected.clone(), next.clone(), cx)
                });
            })
        };
        let mut list = v_flex().gap_3();
        if history.active.is_some() {
            list = list.child(select(None, "Use working pages for new turns"));
        }
        for release in &history.items {
            let current = history.active.as_ref() == Some(&release.id);
            let short = release.id.chars().take(12).collect::<String>();
            let mut header = h_flex()
                .gap_3()
                .child(div().text_color(rush.text).child(format!(
                    "{} · {} · {} pages",
                    release.created_at,
                    short,
                    release.pages.len()
                )));
            if current {
                header = header.child(note("Active for new turns", rush.text_subtle));
            } else {
                header = header.child(select(Some(release.id.clone()), "Use for new turns"));
            }
            let mut row = v_flex().gap_1().p_3().bg(rush.item).child(header);
            for (verb, paths) in [
                ("Added", &release.changes.added),
                ("Changed", &release.changes.updated),
                ("Removed", &release.changes.removed),
            ] {
                if !paths.is_empty() {
                    row = row.child(note(
                        &format!("{} · {}", verb, paths.join(", ")),
                        rush.text_subtle,
                    ));
                }
            }
            for (path, revision) in &release.pages {
                let id = space.to_owned();
                let app = self.app_state.clone();
                let release_id = release.id.clone();
                let path = path.clone();
                let revision = revision.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("{}-{path}", release.id)))
                        .cursor_pointer()
                        .underline()
                        .type_size(TYPE_SECONDARY)
                        .child(path.clone())
                        .on_click(move |_, _, cx| {
                            app.update(cx, |state, cx| {
                                state.open_knowledge_in_release(
                                    id.clone(),
                                    path.clone(),
                                    revision.clone(),
                                    Some(release_id.clone()),
                                    cx,
                                )
                            })
                        }),
                );
            }
            list = list.child(row);
        }
        list.into_any_element()
    }
}
