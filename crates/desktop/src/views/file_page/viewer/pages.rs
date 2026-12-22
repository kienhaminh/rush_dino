//! A PDF on its stage: its pages one under the other, each drawn as it comes into view.

use std::{collections::HashMap, sync::Arc};

use gpui::{
    AnyElement, Context, ImageSource, InteractiveElement as _, IntoElement as _, Keystroke,
    MouseButton, ParentElement as _, RenderImage, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, Window, div, img, point, px,
};
use gpui_component::Disableable as _;
use gpui_kit_assets::IconName as KitIcon;

use super::{FilePage, Shown, Zoom, zoom_tools};
use crate::models::media::pdf::Document;
use crate::models::spaces::human_size;
use crate::theme::{
    DOCK_CLEARANCE, RADIUS_SM, RushTheme, action_icon, dock, dock_gap, dock_number, error_line,
};

/// The widest a page is fitted, whatever the window: a comfortable line to read.
const PAGE_WIDTH: f32 = 860.0;
const EDGE: f32 = 32.0;
const GAP: f32 = 20.0;
const ZOOMS: [f32; 9] = [0.5, 0.67, 0.8, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0];
/// Pages kept drawn before and after the ones in view.
const NEAR: usize = 2;

/// One page's place in the column.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sheet {
    top: f32,
    width: f32,
    height: f32,
}

pub(super) struct PagesView {
    document: Arc<Document>,
    zoom: f32,
    scroll: ScrollHandle,
    /// Pages already drawn, and how many pixels wide.
    drawn: HashMap<usize, (u32, Arc<RenderImage>)>,
    /// Pages that can't be drawn, and why.
    failed: HashMap<usize, String>,
    drawing: bool,
    /// The column as last laid out.
    sheets: Vec<Sheet>,
}

impl PagesView {
    pub(super) fn new(document: Document) -> Self {
        Self {
            document: Arc::new(document),
            zoom: 1.0,
            scroll: ScrollHandle::new(),
            drawn: HashMap::new(),
            failed: HashMap::new(),
            drawing: false,
            sheets: Vec::new(),
        }
    }

    pub(super) fn images(self) -> Vec<Arc<RenderImage>> {
        self.drawn.into_values().map(|(_, image)| image).collect()
    }

    pub(super) fn facts(&self) -> Vec<String> {
        let pages = match self.document.pages.len() {
            1 => "1 page".to_owned(),
            n => format!("{n} pages"),
        };
        vec![pages, human_size(self.document.bytes)]
    }

    fn view_top(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    fn go_to(&self, page: usize) {
        if let Some(sheet) = self.sheets.get(page) {
            let x = self.scroll.offset().x;
            self.scroll.set_offset(point(x, px(GAP - sheet.top)));
        }
    }
}

/// The pages under each other, fitted to `room` times `zoom`: all at the document's one scale,
/// so a wide table is wide and a letter stays a letter.
fn lay_out(pages: &[(f32, f32)], room: f32, zoom: f32) -> Vec<Sheet> {
    let widest = pages.iter().map(|page| page.0).fold(1.0, f32::max);
    let scale = room / widest * zoom;
    let mut top = EDGE;
    pages
        .iter()
        .map(|(width, height)| {
            let sheet = Sheet {
                top,
                width: width * scale,
                height: height * scale,
            };
            top += sheet.height + GAP;
            sheet
        })
        .collect()
}

/// The first and last page with any part between `top` and `bottom`.
fn in_view(sheets: &[Sheet], top: f32, bottom: f32) -> (usize, usize) {
    let first = sheets
        .iter()
        .position(|sheet| sheet.top + sheet.height > top)
        .unwrap_or(sheets.len().saturating_sub(1));
    let last = sheets
        .iter()
        .rposition(|sheet| sheet.top < bottom)
        .unwrap_or(0);
    (first, last.max(first))
}

/// The page being read: the one across the middle of the view.
fn current(sheets: &[Sheet], top: f32, height: f32) -> usize {
    in_view(sheets, top + height / 2.0, top + height / 2.0).0
}

impl FilePage {
    pub(super) fn zoom_pages(&mut self, zoom: Zoom, _: &mut Context<Self>) {
        let Shown::Pages(view) = &mut self.viewer.shown else {
            return;
        };
        let next = match zoom {
            Zoom::In => ZOOMS.iter().copied().find(|stop| *stop > view.zoom + 0.01),
            Zoom::Out => ZOOMS
                .iter()
                .rev()
                .copied()
                .find(|stop| *stop < view.zoom - 0.01),
            Zoom::Fit => Some(1.0),
        };
        let Some(next) = next else { return };
        // The same line stays at the top.
        let offset = view.scroll.offset();
        let grown = next / view.zoom;
        view.scroll
            .set_offset(point(offset.x * grown, offset.y * grown));
        view.zoom = next;
    }

    pub(super) fn page_view_key(&mut self, keys: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Shown::Pages(view) = &self.viewer.shown else {
            return false;
        };
        let height = f32::from(view.scroll.bounds().size.height);
        let at = current(&view.sheets, view.view_top(), height);
        let by = |pixels: f32| {
            let offset = view.scroll.offset();
            let lowest = -view.scroll.max_offset().y;
            let y = (offset.y - px(pixels)).clamp(lowest, px(0.0));
            view.scroll.set_offset(point(offset.x, y));
        };
        match keys.key.as_str() {
            "left" => view.go_to(at.saturating_sub(1)),
            "right" => view.go_to(at + 1),
            "up" => by(-60.0),
            "down" => by(60.0),
            "pageup" => by(-height * 0.9),
            "pagedown" => by(height * 0.9),
            "space" if keys.modifiers.shift => by(-height * 0.9),
            "space" => by(height * 0.9),
            "home" => by(f32::MIN / 2.0),
            "end" => by(f32::MAX / 2.0),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Draws the next page that is in view and not drawn sharp yet, one at a time.
    fn draw_pages(&mut self, density: f32, near: (usize, usize), cx: &mut Context<Self>) {
        let Shown::Pages(view) = &mut self.viewer.shown else {
            return;
        };
        let keep = near.0.saturating_sub(NEAR)..=near.1 + NEAR;
        let far: Vec<usize> = view
            .drawn
            .keys()
            .copied()
            .filter(|page| !keep.contains(page))
            .collect();
        for page in far {
            if let Some((_, image)) = view.drawn.remove(&page) {
                self.viewer.spent.push(image);
            }
        }
        if view.drawing {
            return;
        }
        let wanted = |page: usize| (view.sheets[page].width * density).round() as u32;
        let last = view.sheets.len().saturating_sub(1);
        // What is in view first, then what comes next.
        let next = (near.0..=near.1)
            .chain(near.1 + 1..=near.1 + NEAR)
            .chain(near.0.saturating_sub(NEAR)..near.0)
            .filter(|page| *page <= last && !view.failed.contains_key(page))
            .find(|page| view.drawn.get(page).map(|(width, _)| *width) != Some(wanted(*page)));
        let Some(page) = next else { return };
        view.drawing = true;
        let (document, width) = (view.document.clone(), wanted(page));
        let version = self.viewer.version.clone();
        let drawn = cx
            .background_executor()
            .spawn(async move { document.draw(page, width as f32) });
        cx.spawn(async move |this, cx| {
            let drawn = drawn.await;
            let _ = this.update(cx, |this, cx| {
                if this.viewer.version != version {
                    return;
                }
                let Shown::Pages(view) = &mut this.viewer.shown else {
                    return;
                };
                view.drawing = false;
                match drawn {
                    Ok(image) => {
                        if let Some((_, old)) = view.drawn.insert(page, (width, image)) {
                            this.viewer.spent.push(old);
                        }
                    }
                    Err(error) => {
                        view.failed.insert(page, error);
                    }
                }
                this.viewer.free(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_pages(
        &mut self,
        (width, height): (f32, f32),
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Shown::Pages(view) = &mut self.viewer.shown else {
            return div().into_any_element();
        };
        let room = (width - EDGE * 2.0).clamp(1.0, PAGE_WIDTH);
        view.sheets = lay_out(&view.document.pages, room, view.zoom);
        let top = view.view_top();
        let near = in_view(&view.sheets, top, top + height);
        self.draw_pages(window.scale_factor(), near, cx);
        let Shown::Pages(view) = &self.viewer.shown else {
            return div().into_any_element();
        };
        let widest = view.sheets.iter().map(|s| s.width).fold(0.0, f32::max);
        let column = (widest + EDGE * 2.0).max(width);
        let tall = view
            .sheets
            .last()
            .map_or(0.0, |sheet| sheet.top + sheet.height)
            + f32::from(DOCK_CLEARANCE);
        let sheets = (near.0.saturating_sub(1)..=near.1 + 1)
            .filter_map(|page| Some((page, view.sheets.get(page)?)))
            .map(|(page, sheet)| {
                div()
                    .absolute()
                    .left(px((column - sheet.width) / 2.0))
                    .top(px(sheet.top))
                    .w(px(sheet.width))
                    .h(px(sheet.height))
                    .rounded(crate::theme::RADIUS_MARK)
                    .overflow_hidden()
                    .shadow(rush.shadow_float())
                    // Paper is white in the dark theme too.
                    .bg(gpui::white())
                    .children(
                        view.drawn
                            .get(&page)
                            .map(|(_, image)| img(ImageSource::Render(image.clone())).size_full()),
                    )
                    .children(view.failed.get(&page).map(|error| {
                        div()
                            .p_4()
                            .rounded(RADIUS_SM)
                            .child(error_line(error, &rush))
                    }))
            });
        let at = current(&view.sheets, top, height);
        let count = view.sheets.len();
        let mut tools = Vec::new();
        if count > 1 {
            let go = |to: usize| {
                cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                    if let Shown::Pages(view) = &this.viewer.shown {
                        view.go_to(to);
                        cx.notify();
                    }
                })
            };
            let (back, on) = (go(at.saturating_sub(1)), go(at + 1));
            tools.extend([
                action_icon("viewer-previous", KitIcon::ChevronUp, "Previous page")
                    .disabled(at == 0)
                    .on_click(back)
                    .into_any_element(),
                dock_number(format!("{} / {count}", at + 1), 44.0, &rush),
                action_icon("viewer-next", KitIcon::ChevronDown, "Next page")
                    .disabled(at + 1 >= count)
                    .on_click(on)
                    .into_any_element(),
                dock_gap(&rush).into_any_element(),
            ]);
        }
        let zoom = view.zoom;
        tools.extend(zoom_tools(
            zoom,
            (zoom <= ZOOMS[0], zoom >= ZOOMS[ZOOMS.len() - 1]),
            zoom == 1.0,
            &rush,
            cx,
        ));
        div()
            .absolute()
            .size_full()
            .bg(rush.item)
            .child(
                div()
                    .id("viewer-pages")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&view.scroll)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
                    )
                    .on_pinch(cx.listener(|this, event: &gpui::PinchEvent, _, cx| {
                        if let Shown::Pages(view) = &mut this.viewer.shown {
                            view.zoom = (view.zoom * (1.0 + event.delta))
                                .clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
                            cx.notify();
                        }
                    }))
                    .child(div().relative().w(px(column)).h(px(tall)).children(sheets)),
            )
            .child(dock(tools, &rush))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a page is stretched to its neighbour's width, pages overlap, or the
    // number in the dock is off by one at the ends.
    #[test]
    fn pages_keep_their_shapes_and_the_number_follows_the_scroll() {
        let sheets = lay_out(
            &[(600.0, 800.0), (300.0, 800.0), (600.0, 400.0)],
            300.0,
            1.0,
        );
        assert_eq!((sheets[0].width, sheets[0].height), (300.0, 400.0));
        assert_eq!((sheets[1].width, sheets[1].height), (150.0, 400.0));
        assert!(
            sheets
                .windows(2)
                .all(|two| two[1].top == two[0].top + two[0].height + GAP)
        );
        assert_eq!(current(&sheets, 0.0, 500.0), 0);
        assert_eq!(current(&sheets, sheets[1].top - GAP, 500.0), 1);
        assert_eq!(current(&sheets, 10_000.0, 500.0), 2);
        assert_eq!(in_view(&sheets, 0.0, 500.0), (0, 1));
        assert_eq!(in_view(&[], 0.0, 500.0), (0, 0));
    }
}
