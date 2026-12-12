//! Knowledge inside a Space's Library: a Knowledge page is a Markdown file with OKF
//! frontmatter, so its actions live on its file row, the Space's own (bundles, releases) in
//! the header menu, and Dreaming's pending proposals sit atop the Space's files.

use gpui_component::menu::PopupMenu;

use super::*;
use crate::models::spaces::{
    KnowledgePage, PROMOTION_REASONS, ShareState, TreeEntry, applied_promotion, evidence_source,
    pending_promotions, share_state,
};

/// What a file row knows when its file is a Knowledge page.
#[derive(Clone)]
pub(super) struct KnowledgeFile {
    page: KnowledgePage,
    share: ShareState,
    /// The applied proposal that wrote this page, which can be undone.
    promotion: Option<String>,
}

impl KnowledgeFile {
    /// The tags its file row shows after the name: shared with the team, superseded, and
    /// overdue for review, which needs a look (`true`).
    pub(super) fn tags(&self) -> impl Iterator<Item = (&'static str, bool)> {
        [
            self.share.label().map(|label| (label, false)),
            self.page
                .superseded_by
                .as_ref()
                .map(|_| ("Superseded", false)),
            self.page.stale.then_some(("Review overdue", true)),
        ]
        .into_iter()
        .flatten()
    }
}

impl SpacesView {
    /// The Knowledge page behind a file row, once the Space's pages are read.
    pub(super) fn knowledge_file(
        &self,
        space: &FolderSpace,
        entry: &TreeEntry,
        cx: &Context<Self>,
    ) -> Option<KnowledgeFile> {
        let spaces = &self.app_state.read(cx).spaces;
        let page = spaces
            .knowledge
            .get(&space.id)
            .and_then(Load::ready)?
            .iter()
            .find(|page| page.path == entry.path)?
            .clone();
        let shared = spaces
            .shared_knowledge
            .ready()
            .map_or(&[][..], Vec::as_slice);
        let promotion = spaces
            .knowledge_promotions
            .ready()
            .and_then(|items| applied_promotion(items, &space.id, &page.path))
            .map(|item| item.id.clone());
        Some(KnowledgeFile {
            share: share_state(shared, &page),
            page,
            promotion,
        })
    }

    /// The header's More menu for the open Space: Knowledge bundles and releases.
    pub(super) fn render_space_menu(&self, space: &FolderSpace, cx: &Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let id = space.id.clone();
        header_icon_button("space-more", KitIcon::Ellipsis, "More")
            .dropdown_menu(move |menu, _, _| {
                let (import, export, releases) = (entity.clone(), entity.clone(), entity.clone());
                let (export_id, releases_id) = (id.clone(), id.clone());
                menu.min_w(px(230.0))
                    .item(PopupMenuItem::new("Import Knowledge bundle…").on_click(
                        move |_, window, cx| {
                            let _ = import.update(cx, |this, cx| this.import_bundle(window, cx));
                        },
                    ))
                    .item(PopupMenuItem::new("Export Knowledge bundle…").on_click(
                        move |_, window, cx| {
                            let _ = export.update(cx, |this, cx| {
                                this.export_bundle(export_id.clone(), window, cx)
                            });
                        },
                    ))
                    .separator()
                    .item(
                        PopupMenuItem::new("Knowledge releases").on_click(move |_, _, cx| {
                            let _ = releases.update(cx, |this, cx| {
                                this.releases_open = true;
                                this.app_state.update(cx, |state, cx| {
                                    state.load_releases(releases_id.clone(), cx)
                                });
                                cx.notify();
                            });
                        }),
                    )
            })
            .into_any_element()
    }

    fn import_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Knowledge bundle".into()),
        });
        let state = self.app_state.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = choice.await
                && let Some(path) = paths.into_iter().next()
            {
                state.update(cx, |state, cx| state.import_knowledge_bundle(path, cx));
            }
        })
        .detach();
    }

    fn export_bundle(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
        let choice = cx.prompt_for_new_path(&dir, Some("Knowledge.zip"));
        let state = self.app_state.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(path))) = choice.await {
                state.update(cx, |state, cx| state.export_knowledge_bundle(id, path, cx));
            }
        })
        .detach();
    }

    /// The Space's Knowledge releases in place of its files, with a way back.
    pub(super) fn render_releases_page(
        &self,
        space: &FolderSpace,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let error = self.app_state.read(cx).spaces.action_error.clone();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .px(padding)
                    .pt(padding)
                    .pb_4()
                    .child(
                        div()
                            .flex_1()
                            .child(section_heading("Knowledge releases", rush)),
                    )
                    .child(
                        secondary_button("releases-done")
                            .label("Back to files")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.releases_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(error, |page, error| {
                page.child(
                    div()
                        .px(padding)
                        .pb_3()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .id("releases-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(padding)
                    .pb(padding)
                    .child(self.render_releases(&space.id, rush, cx)),
            )
            .into_any_element()
    }

    /// Dreaming's pending proposals for this Space, or nothing when none wait.
    pub(super) fn render_proposals(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        let items = match &state.spaces.knowledge_promotions {
            Load::Ready(items) => pending_promotions(items, &space.id),
            Load::Failed(err) => {
                return Some(note(
                    &format!("Dreaming's proposals could not be read: {err}"),
                    rush.danger,
                ));
            }
            _ => return None,
        };
        if items.is_empty() {
            return None;
        }
        let rows = items.into_iter().map(|item| {
            let promote_state = self.app_state.clone();
            let reject_state = self.app_state.clone();
            let (promote_id, reject_id) = (item.id.clone(), item.id.clone());
            h_flex()
                .w_full()
                .px(px(14.0))
                .py_2p5()
                .gap_3()
                .items_start()
                .child(
                    div().pt(px(1.0)).child(
                        Icon::new(KitIcon::Sparkles)
                            .size(px(16.0))
                            .text_color(rush.icon),
                    ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(TYPE_BODY)
                                .line_height(px(20.0))
                                .text_color(rush.text)
                                .child(item.text.clone()),
                        )
                        .children(item.evidence.iter().map(|evidence| {
                            div()
                                .truncate()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(format!(
                                    "{}: {}",
                                    evidence_source(&evidence.provenance),
                                    evidence.content
                                ))
                        }))
                        .when(item.evidence.is_empty(), |text| {
                            text.child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child("Its evidence is gone, so it can only be rejected."),
                            )
                        }),
                )
                .when(!item.evidence.is_empty(), |row| {
                    row.child(
                        secondary_button(SharedString::from(format!("promote-{}", item.id)))
                            .flex_shrink_0()
                            .label("Promote to Knowledge")
                            .on_click(move |_, _, cx| {
                                promote_state.update(cx, |state, cx| {
                                    state.knowledge_promotion_action(
                                        promote_id.clone(),
                                        "apply",
                                        String::new(),
                                        cx,
                                    )
                                });
                            }),
                    )
                })
                .child(
                    secondary_button(SharedString::from(format!("reject-{}", item.id)))
                        .flex_shrink_0()
                        .label("Reject")
                        .dropdown_menu(move |menu, _, _| {
                            PROMOTION_REASONS
                                .iter()
                                .fold(menu, |menu, &(reason, words)| {
                                    let (state, id) = (reject_state.clone(), reject_id.clone());
                                    menu.item(
                                        PopupMenuItem::new(format!("Reject: {words}")).on_click(
                                            move |_, _, cx| {
                                                state.update(cx, |state, cx| {
                                                    state.knowledge_promotion_action(
                                                        id.clone(),
                                                        "reject",
                                                        reason.to_owned(),
                                                        cx,
                                                    )
                                                });
                                            },
                                        ),
                                    )
                                })
                        }),
                )
                .into_any_element()
        });
        Some(
            v_flex()
                .gap(px(SECTION_GAP))
                .child(
                    div()
                        .min_h(px(28.0))
                        .flex()
                        .items_center()
                        .px(px(2.0))
                        .child(crate::theme::section_label("Proposed by Dreaming", &rush)),
                )
                .child(crate::theme::grouped_list(rows, &rush))
                .into_any_element(),
        )
    }
}

/// A Knowledge page's own actions at the top of its file row's menu: sharing with the team,
/// verifying this revision, its rule, and undoing the proposal that wrote it.
pub(super) fn file_menu(menu: PopupMenu, app: Entity<AppState>, file: KnowledgeFile) -> PopupMenu {
    let KnowledgeFile {
        page,
        share,
        promotion,
    } = file;
    let mut menu = menu;
    let share_label = match share {
        ShareState::NotShared => Some("Share with team"),
        ShareState::SharedEarlier => Some("Share this version"),
        ShareState::Shared => None,
    };
    if let Some(label) = share_label {
        let (state, page) = (app.clone(), page.clone());
        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            state.update(cx, |state, cx| {
                state.share_knowledge(
                    page.space_id.clone(),
                    page.path.clone(),
                    page.revision.clone(),
                    cx,
                )
            });
        }));
    }
    if share != ShareState::NotShared {
        let (state, page) = (app.clone(), page.clone());
        menu = menu.item(
            PopupMenuItem::new("Stop sharing").on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.unshare_knowledge(page.space_id.clone(), page.path.clone(), cx)
                });
            }),
        );
    }
    if page.reviewed_at.is_none() {
        let (state, page) = (app.clone(), page.clone());
        menu = menu.item(
            PopupMenuItem::new("Mark as verified").on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.verify_knowledge(
                        page.space_id.clone(),
                        page.path.clone(),
                        page.revision.clone(),
                        cx,
                    )
                });
            }),
        );
    }
    if page
        .page_type
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("policy"))
    {
        let (state, page) = (app.clone(), page.clone());
        menu = menu.item(
            PopupMenuItem::new("Manage rule").on_click(move |_, window, cx| {
                policies::open(state.clone(), page.clone(), window, cx);
            }),
        );
    }
    if let Some(id) = promotion {
        for &(reason, words) in &PROMOTION_REASONS {
            let (state, id) = (app.clone(), id.clone());
            menu = menu.item(
                PopupMenuItem::new(format!("Undo promotion: {words}")).on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.knowledge_promotion_action(id.clone(), "undo", reason.to_owned(), cx)
                    });
                }),
            );
        }
    }
    menu.separator()
}
