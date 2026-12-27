//! Read-only delivered Markdown viewer, styled as a Notion-like page.
use std::path::PathBuf;

use super::notion;
use crate::models::markdown;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, TYPE_SECONDARY, toolbar_button, toolbar_page, toolbar_title,
};
use crate::views::links;
use gpui::{
    AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::{Root, TitleBar, h_flex, v_flex};

struct ReadonlyView {
    title: String,
    subtitle: &'static str,
    content: String,
    local_path: Option<PathBuf>,
    properties_collapsed: bool,
}

impl Render for ReadonlyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rush = *cx.rush_theme();
        rush.native_toolbar &= !window.is_fullscreen();
        let meta = markdown::frontmatter_meta(&self.content);
        let (_, body) = markdown::parts(&self.content);
        let entity = cx.entity().downgrade();
        let header = notion::render_page_header(
            meta.title.as_deref(),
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
        let content = notion::render_notion_markdown_body(
            "delivered-markdown-body",
            body.to_owned(),
            rush,
            |href, _, cx| links::open_message_link(href, cx),
        );
        let body = v_flex()
            .w_full()
            .max_w(notion::NOTION_PAGE_MAX_WIDTH)
            .mx_auto()
            .px(px(40.0))
            .pt(px(28.0))
            .pb(px(96.0))
            .children(header)
            .child(content);
        toolbar_page(v_flex().size_full(), &rush)
            .text_color(rush.text)
            .children(crate::shell::window_titlebar(self.title.clone(), cx))
            .child(
                h_flex()
                    .h(crate::shell::WINDOW_HEADER_HEIGHT)
                    .flex_shrink_0()
                    .pl(crate::shell::lights_padding(
                        px(20.),
                        px(0.),
                        crate::shell::traffic_lights_hidden(window),
                    ))
                    .pr(crate::shell::HEADER_EDGE_INSET)
                    .gap_2()
                    .items_center()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                toolbar_title(div())
                                    .min_w_0()
                                    .truncate()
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
                    .when_some(self.local_path.clone(), |row, path| {
                        row.child(
                            toolbar_button("revision-reveal", &rush)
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

pub fn open_markdown(
    title: String,
    content: String,
    local_path: Option<PathBuf>,
    cx: &mut gpui::App,
) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(860.0), px(700.0)),
            cx,
        ))),
        app_id: Some(crate::macos_app::APP_BUNDLE_ID.to_owned()),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(title.clone().into()),
            traffic_light_position: Some(crate::shell::TRAFFIC_LIGHTS_ORIGIN),
            ..TitleBar::title_bar_options()
        }),
        #[cfg(target_os = "macos")]
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..TitleBar::window_options()
    };
    let _ = cx.open_window(options, move |window, cx| {
        let view = cx.new(|_| ReadonlyView {
            title,
            subtitle: "Delivered document",
            content,
            local_path,
            properties_collapsed: false,
        });
        cx.new(|cx| {
            Root::new(view, window, cx)
                .bg(gpui::transparent_black())
                .font_weight(crate::fonts::UI_BODY_WEIGHT)
                .font_features(crate::fonts::ui_font_features())
        })
    });
}

#[cfg(feature = "visual-snapshot")]
pub fn preview(content: &str, window: &mut Window, cx: &mut gpui::App) -> gpui::Entity<Root> {
    let page = cx.new(|_| ReadonlyView {
        title: "Launch notes".into(),
        subtitle: "Revision 2",
        content: content.into(),
        local_path: None,
        properties_collapsed: false,
    });
    cx.new(|cx| {
        Root::new(page, window, cx)
            .font_weight(crate::fonts::UI_BODY_WEIGHT)
            .font_features(crate::fonts::ui_font_features())
    })
}
