//! Read-only delivered project and Knowledge revisions.
use crate::models::spaces::{KnowledgePage, ResultFile};
use crate::theme::{ActiveRushTheme as _, TYPE_BODY, TYPE_SECONDARY};
use gpui::{
    AppContext as _, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use gpui_component::{Root, TitleBar, v_flex};

enum Contents {
    Text(String),
    Knowledge(Box<KnowledgePage>),
    Files(Vec<ResultFile>),
}
struct RevisionView {
    title: String,
    contents: Contents,
}

impl Render for RevisionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let body = match &self.contents {
            Contents::Text(text) => div()
                .text_size(TYPE_BODY)
                .child(text.clone())
                .into_any_element(),
            Contents::Knowledge(page) => {
                use gpui_component::{
                    highlighter::HighlightTheme,
                    text::{TextView, TextViewStyle},
                };
                let id = page.space_id.clone();
                let path = page.path.clone();
                let revision = page.revision.clone();
                let release = page.release.clone();
                div()
                    .text_size(TYPE_BODY)
                    .child(
                        TextView::markdown(
                            "knowledge-revision-body",
                            super::file_window::markdown_body(&page.content)
                                .1
                                .to_owned(),
                        )
                        .on_link_click(move |href, _, _, cx| {
                            if let Some(url) = super::file_window::markdown_link(&id, &path, href) {
                                if let crate::models::spaces::MessageLink::SpaceFile {
                                    space_id,
                                    path: target,
                                } = crate::models::spaces::message_link(&url)
                                {
                                    super::links::historical_reference(
                                        space_id,
                                        path.clone(),
                                        revision.clone(),
                                        target,
                                        release.clone(),
                                        cx,
                                    );
                                } else {
                                    super::links::open_message_link(&url, cx);
                                }
                            }
                        })
                        .selectable(true)
                        .style(TextViewStyle {
                            is_dark: rush.is_dark,
                            highlight_theme: if rush.is_dark {
                                HighlightTheme::default_dark()
                            } else {
                                HighlightTheme::default_light()
                            },
                            ..Default::default()
                        }),
                    )
                    .into_any_element()
            }
            Contents::Files(files) => v_flex()
                .gap_1()
                .children(files.iter().enumerate().map(|(index, file)| {
                    let link = format!("rushdino://source/{}", file.source_id);
                    div()
                        .id(SharedString::from(format!("revision-file-{index}")))
                        .px_3()
                        .py_2()
                        .bg(rush.item)
                        .hover(|row| row.bg(rush.item_raised))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| crate::views::links::open_message_link(&link, cx))
                        .child(file.path.clone())
                }))
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(rush.canvas)
            .text_color(rush.text)
            .child(
                div()
                    .px_5()
                    .pt_5()
                    .pb_3()
                    .text_size(TYPE_SECONDARY)
                    .child(format!("{} · Saved revision", self.title)),
            )
            .child(
                div()
                    .id("revision-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pb_5()
                    .child(body),
            )
    }
}

fn open(title: String, contents: Contents, cx: &mut gpui::App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(800.0), px(650.0)),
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
        let view = cx.new(|_| RevisionView { title, contents });
        cx.new(|cx| Root::new(view, window, cx))
    });
}

pub fn open_text(title: String, text: String, cx: &mut gpui::App) {
    open(title, Contents::Text(text), cx);
}
pub fn open_project(title: String, files: Vec<ResultFile>, cx: &mut gpui::App) {
    open(title, Contents::Files(files), cx);
}

pub fn open_knowledge(page: KnowledgePage, cx: &mut gpui::App) {
    open(
        format!(
            "{} · {}",
            page.title,
            page.revision.chars().take(12).collect::<String>()
        ),
        Contents::Knowledge(Box::new(page)),
        cx,
    );
}
