//! Reading layout for a document opened beside its conversation. Keep ordinary
//! Markdown together so links, fenced code and tables use the document renderer.
use super::{FilePage, notion};
use crate::{
    models::{markdown as doc, spaces::file_stem},
    theme::{
        DOCUMENT_BODY, DOCUMENT_SERIF, DOCUMENT_TITLE, RushTheme, TYPE_TITLE, TagTone,
        TypeScale as _, tag,
    },
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use markdown::mdast::Node;

#[derive(Default)]
pub(super) struct Reading {
    source: SharedString,
    title: Option<String>,
    pieces: Vec<Piece>,
}

enum Piece {
    Heading(String),
    Markdown(String),
}

impl Reading {
    fn parse(source: SharedString) -> Self {
        let (mut title, body) = doc::titled(&source);
        let mut pieces = Vec::new();
        let mut start = 0;
        if let Ok(Node::Root(root)) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) {
            // Definitions may be referenced in other sections. Preserve their shared scope.
            let linked = root
                .children
                .iter()
                .any(|n| matches!(n, Node::Definition(_) | Node::FootnoteDefinition(_)));
            for (index, node) in root.children.iter().enumerate() {
                let Node::Heading(h) = node else { continue };
                let Some(pos) = &h.position else { continue };
                if h.depth > 2
                    || (linked && index != 0)
                    || h.children.iter().any(|n| {
                        !matches!(
                            n,
                            Node::Text(_)
                                | Node::Strong(_)
                                | Node::Emphasis(_)
                                | Node::InlineCode(_)
                        )
                    })
                {
                    continue;
                }
                let Some(before) = body.get(start..pos.start.offset) else {
                    continue;
                };
                if !before.trim().is_empty() {
                    pieces.push(Piece::Markdown(
                        before.trim_matches(['\r', '\n']).to_owned(),
                    ));
                }
                if index == 0 && h.depth == 1 {
                    title = Some(node.to_string());
                } else {
                    pieces.push(Piece::Heading(node.to_string()));
                }
                start = pos.end.offset;
            }
        }
        let rest = body[start..].trim_matches(['\r', '\n']);
        if !rest.is_empty() {
            pieces.push(Piece::Markdown(rest.to_owned()));
        }
        Self {
            source,
            title,
            pieces,
        }
    }
}

impl FilePage {
    pub(super) fn read_artifact(
        &mut self,
        source: SharedString,
        width: f32,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.document.reading.source != source {
            self.document.reading = Reading::parse(source);
        }
        let page = &self.document.reading;
        let meta = doc::frontmatter_meta(&page.source);
        let title = page
            .title
            .clone()
            .unwrap_or_else(|| file_stem(&self.path).to_owned());
        let saved = self
            .document
            .page
            .earlier
            .as_ref()
            .map(|earlier| earlier.version.saved_at.as_str())
            .or_else(|| self.document.saved_at())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%b %-d, %Y")
                    .to_string()
            });
        let view = cx.weak_entity();
        let properties = notion::render_page_header(
            None,
            &meta.properties,
            self.document.properties_collapsed,
            Some("artifact-properties"),
            Some(Box::new(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.document.properties_collapsed = !this.document.properties_collapsed;
                    cx.notify();
                });
            })),
            rush,
        );
        let compact = width < 600.;
        let column = v_flex()
            .w_full()
            .max_w(px(752.))
            .mx_auto()
            .px(px(if compact { 20. } else { 40. }))
            .pt(px(if compact { 32. } else { 70. }))
            .pb(px(108.))
            .text_color(rush.text)
            .child(
                div()
                    .font_family(DOCUMENT_SERIF)
                    .type_size(if compact {
                        crate::theme::TYPE_HEADING
                    } else {
                        DOCUMENT_TITLE
                    })
                    .child(title),
            )
            .children(saved.map(|at| {
                h_flex()
                    .mt_2()
                    .child(tag(at, TagTone::Neutral, &rush).type_size(crate::theme::TYPE_SECONDARY))
            }))
            .children(properties.map(|p| div().mt_4().child(p)))
            .children(page.pieces.iter().enumerate().map(|(ix, piece)| {
                match piece {
                    Piece::Heading(text) => div()
                        .mt(px(if ix == 0 { 36. } else { 44. }))
                        .font_family(DOCUMENT_SERIF)
                        .type_size(TYPE_TITLE)
                        .child(text.clone())
                        .into_any_element(),
                    Piece::Markdown(md) => {
                        let space = self.space_id.clone();
                        let path = self.path.clone();
                        div()
                            .id(("artifact-section", ix))
                            .mt(px(if ix == 0 { 32. } else { 10. }))
                            .child(notion::markdown_body(
                                "artifact-text",
                                md.clone(),
                                rush,
                                DOCUMENT_BODY,
                                move |href, _, cx| {
                                    if let Some(link) = doc::link(&space, &path, href) {
                                        crate::views::links::open_message_link(&link, cx);
                                    }
                                },
                            ))
                            .into_any_element()
                    }
                }
            }));
        div()
            .id("artifact-reading")
            .size_full()
            .overflow_y_scroll()
            .child(column)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn artifact_reading_keeps_tables_and_code_in_their_sections() {
        let page=Reading::parse("---\ntitle: Other\n---\n# **Đà Nẵng**\n\n## Điểm đến\n\n| A | B |\n|---|---|\n| a | b |\n\n```\n## sample\n```".into());
        assert_eq!(page.title.as_deref(), Some("Đà Nẵng"));
        assert!(
            matches!(&page.pieces[..],[Piece::Heading(h),Piece::Markdown(md)] if h=="Điểm đến" && md.contains("| a | b |") && md.contains("## sample"))
        );
    }
}
