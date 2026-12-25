//! Stands in for the system's glass, which no capture has: what lies behind in strong colours,
//! under as thin a veil as the system leaves over it.
use gpui::{
    AnyView, Background, Context, Hsla, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div, linear_color_stop, linear_gradient,
};
use rushdino_desktop::theme::{ActiveRushTheme as _, RushTheme};

/// What lies behind the window.
pub fn desktop(rush: &RushTheme) -> Background {
    linear_gradient(
        160.0,
        linear_color_stop(rush.series.indigo, 0.1),
        linear_color_stop(rush.series.amber, 0.9),
    )
}

/// What the glass leaves over it.
pub fn veil(rush: &RushTheme) -> Hsla {
    rush.canvas.alpha(if rush.is_dark { 0.68 } else { 0.72 })
}

/// The app's window on a sheet of glass as large as it is.
pub struct OnGlass(pub AnyView);

impl Render for OnGlass {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        div()
            .size_full()
            .bg(desktop(&rush))
            .child(div().size_full().bg(veil(&rush)).child(self.0.clone()))
    }
}
