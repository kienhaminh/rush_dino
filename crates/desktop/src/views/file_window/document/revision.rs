//! Read-only Markdown and Knowledge revisions, styled as Notion-like pages.
use std::path::PathBuf;

use super::{markdown, notion};
use crate::models::spaces::{KnowledgePage, MessageLink, message_link};
use crate::theme::TypeScale as _;
use crate::theme::{ActiveRushTheme as _, TYPE_SECONDARY, ghost_button};
use crate::views::links;
use gpui::{
    AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::{Root, TitleBar, h_flex, v_flex};

enum Contents {
    Knowledge(Box<KnowledgePage>),
    Markdown {
        content: String,
        local_path: Option<PathBuf>,
    },
}

struct RevisionView {
    title: String,
    subtitle: &'static str,
    contents: Contents,
    properties_collapsed: bool,
}

impl Render for RevisionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (content, fallback_title, local_path) = match &self.contents {
            Contents::Knowledge(page) => (page.content.as_str(), Some(page.title.as_str()), None),
            Contents::Markdown {
                content,
                local_path,
            } => (content.as_str(), None, local_path.clone()),
        };
        let meta = markdown::frontmatter_meta(content);
        let (_, body) = markdown::parts(content);
        let entity = cx.entity().downgrade();
        let header = notion::render_page_header(
            meta.title.as_deref().or(fallback_title),
            &meta.properties,
            self.properties_collapsed,
            Some("revision-props-toggle"),
            Some(Box::new(move |_, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.properties_collapsed = !this.properties_collapsed;
                    cx.notify();
                });
            })),
            rush,
        );
        // Space links in a saved revision must resolve against the historical release.
        let content = match &self.contents {
            Contents::Knowledge(page) => {
                let id = page.space_id.clone();
                let path = page.path.clone();
                let revision = page.revision.clone();
                let release = page.release.clone();
                notion::render_notion_markdown_body(
                    "knowledge-revision-body",
                    body.to_owned(),
                    rush,
                    move |href, _, cx| {
                        let Some(url) = markdown::link(&id, &path, href) else {
                            return;
                        };
                        if let MessageLink::SpaceFile {
                            space_id,
                            path: target,
                        } = message_link(&url)
                        {
                            links::historical_reference(
                                space_id,
                                path.clone(),
                                revision.clone(),
                                target,
                                release.clone(),
                                cx,
                            );
                        } else {
                            links::open_message_link(&url, cx);
                        }
                    },
                )
            }
            Contents::Markdown { .. } => notion::render_notion_markdown_body(
                "delivered-markdown-body",
                body.to_owned(),
                rush,
                |href, _, cx| links::open_message_link(href, cx),
            ),
        };
        let body = v_flex()
            .w_full()
            .max_w(notion::NOTION_PAGE_MAX_WIDTH)
            .mx_auto()
            .px(px(40.0))
            .pt(px(28.0))
            .pb(px(96.0))
            .children(header)
            .child(content);
        v_flex()
            .size_full()
            .bg(rush.canvas)
            .text_color(rush.text)
            .children(crate::shell::window_titlebar(self.title.clone(), cx))
            .child(
                h_flex()
                    .h(px(40.0))
                    .flex_shrink_0()
                    .px_5()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(self.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child(self.subtitle),
                            ),
                    )
                    .when_some(local_path, |row, path| {
                        row.child(
                            ghost_button("revision-reveal")
                                .label("Show in Finder")
                                .on_click(move |_, _, _| {
                                    let _ = links::reveal_source(&path);
                                }),
                        )
                    })
                    .child(crate::theme::tag(
                        "Read-only",
                        crate::theme::TagTone::Neutral,
                        &rush,
                    )),
            )
            .child(
                div()
                    .id("revision-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
    }
}

fn open(title: String, subtitle: &'static str, contents: Contents, cx: &mut gpui::App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(860.0), px(700.0)),
            cx,
        ))),
        app_id: Some(crate::macos_app::APP_BUNDLE_ID.to_owned()),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(title.clone().into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    let _ = cx.open_window(options, move |window, cx| {
        let view = cx.new(|_| RevisionView {
            title,
            subtitle,
            contents,
            properties_collapsed: false,
        });
        cx.new(|cx| {
            Root::new(view, window, cx)
                .font_weight(crate::fonts::UI_BODY_WEIGHT)
                .font_features(crate::fonts::ui_font_features())
        })
    });
}

pub fn open_knowledge(page: KnowledgePage, cx: &mut gpui::App) {
    open(
        format!(
            "{} — {}",
            page.title,
            page.revision.chars().take(12).collect::<String>()
        ),
        "Saved revision",
        Contents::Knowledge(Box::new(page)),
        cx,
    );
}

pub fn open_markdown(
    title: String,
    content: String,
    local_path: Option<PathBuf>,
    cx: &mut gpui::App,
) {
    open(
        title,
        "Delivered document",
        Contents::Markdown {
            content,
            local_path,
        },
        cx,
    );
}

#[cfg(feature = "visual-snapshot")]
pub fn preview(content: &str, window: &mut Window, cx: &mut gpui::App) -> gpui::Entity<Root> {
    let page = cx.new(|_| RevisionView {
        title: "Launch notes".into(),
        subtitle: "Revision 2",
        contents: Contents::Markdown {
            content: content.into(),
            local_path: None,
        },
        properties_collapsed: false,
    });
    cx.new(|cx| {
        Root::new(page, window, cx)
            .font_weight(crate::fonts::UI_BODY_WEIGHT)
            .font_features(crate::fonts::ui_font_features())
    })
}
