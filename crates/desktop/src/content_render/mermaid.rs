use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div,
};
use gpui_component::clipboard::Clipboard;
use gpui_kit_assets::IconName as KitIcon;

use crate::native_ui::diagram::{
    DiagramInput, NativeDiagram, infer_diagram_kind, infer_diagram_title,
};
use crate::theme::{RushTheme, action_icon};

use super::{card_header, card_shell, render_mono_source};

pub fn render_mermaid_card(
    element_id: SharedString,
    source: String,
    rush: RushTheme,
) -> AnyElement {
    MermaidCardBubble {
        element_id,
        source,
        rush,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct MermaidCardBubble {
    element_id: SharedString,
    source: String,
    rush: RushTheme,
}

impl RenderOnce for MermaidCardBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let show_code_state = window.use_keyed_state(
            (
                gpui::ElementId::from(self.element_id.clone()),
                "mermaid-source",
            ),
            cx,
            |_, _| false,
        );
        let show_code = *show_code_state.read(cx);
        let title = infer_diagram_title(&self.source);
        let kind = infer_diagram_kind(&self.source);
        let toggle_state = show_code_state.clone();

        let header = card_header(KitIcon::Boxes, title, Some(kind.title()), self.rush)
            .child(
                action_icon(
                    SharedString::from(format!("{}-diag-code", self.element_id)),
                    if show_code {
                        KitIcon::Eye
                    } else {
                        KitIcon::Code
                    },
                    if show_code {
                        "Show diagram"
                    } else {
                        "View source"
                    },
                )
                .on_click(move |_, _, cx| {
                    toggle_state.update(cx, |v, cx| {
                        *v = !*v;
                        cx.notify();
                    });
                }),
            )
            .child(
                Clipboard::new(SharedString::from(format!("{}-diag-copy", self.element_id)))
                    .value(self.source.clone())
                    .tooltip("Copy source"),
            );

        let body = if show_code {
            render_mono_source(
                SharedString::from(format!("{}-diag-src", self.element_id)),
                &self.source,
                self.rush,
            )
        } else {
            div()
                .w_full()
                .p_3()
                .bg(self.rush.canvas)
                .child(NativeDiagram::new(
                    SharedString::from(format!("{}-diag-canvas", self.element_id)),
                    None,
                    DiagramInput::Mermaid(self.source),
                    self.rush,
                    None,
                    false,
                ))
                .into_any_element()
        };

        card_shell(
            SharedString::from(format!("{}-diag-card", self.element_id)),
            self.rush,
        )
        .child(header)
        .child(body)
    }
}
