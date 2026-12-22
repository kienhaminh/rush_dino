use gpui::{AnyElement, App, IntoElement, RenderOnce, SharedString, Window};

use crate::native_ui::diagram::{DiagramInput, NativeDiagram};
use crate::theme::RushTheme;

use super::{part_frame, render_mono_source, source_copy, source_toggle};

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
        let source_state = window.use_keyed_state(
            (
                gpui::ElementId::from(self.element_id.clone()),
                "mermaid-source",
            ),
            cx,
            |_, _| false,
        );
        let id = |part: &str| SharedString::from(format!("{}-diag-{part}", self.element_id));
        let buttons = vec![
            source_toggle(id("code"), &source_state, cx).into_any_element(),
            source_copy(id("copy"), self.source.clone()).into_any_element(),
        ];

        if *source_state.read(cx) {
            let lines = render_mono_source(id("src"), &self.source, self.rush);
            return part_frame(self.rush.sunken, lines, buttons, self.rush).into_any_element();
        }
        NativeDiagram::new(
            id("canvas"),
            None,
            DiagramInput::Mermaid(self.source),
            self.rush,
            None,
        )
        .controls(buttons)
        .into_any_element()
    }
}
