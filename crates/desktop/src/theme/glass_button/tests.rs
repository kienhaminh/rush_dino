use std::cell::Cell;

use gpui::{AppContext as _, Entity, Render, TestAppContext, VisualTestContext, px};
use gpui_component::Root;

use super::system::Native;
use super::*;

struct Page {
    presses: Rc<Cell<usize>>,
    label: &'static str,
    gone: bool,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let presses = self.presses.clone();
        div().size_full().relative().when(!self.gone, |page| {
            page.child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .right(px(8.0))
                    .child(glass_button(
                        "details",
                        IconName::PanelRight,
                        self.label,
                        move |_, _| presses.set(presses.get() + 1),
                    )),
            )
        })
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Page>, Native, &mut VisualTestContext) {
    let native = Native::default();
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::theme::init_theme(cx);
        cx.set_global(native.clone());
    });
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let page = cx.new(|_| Page {
            presses: Rc::default(),
            label: "Hide details",
            gone: false,
        });
        made = Some(page.clone());
        Root::new(page, window, cx)
    });
    cx.run_until_parked();
    (made.unwrap(), native, cx)
}

fn change(page: &Entity<Page>, cx: &mut VisualTestContext, change: impl FnOnce(&mut Page)) {
    page.update(cx, |page, cx| {
        change(page);
        cx.notify();
    });
    cx.run_until_parked();
}

// Failure cases: the system's button lies elsewhere than the page's own, keeps an old label, or
// is pressed for nothing.
#[gpui::test]
fn the_systems_button_stands_in_for_the_pages(cx: &mut TestAppContext) {
    let (page, native, cx) = open(cx);
    let look = native.shown.borrow().clone().expect("it is there");
    assert_eq!(look.place.size.width, super::super::TOOLBAR_HEIGHT);
    assert_eq!(look.place.size.height, super::super::TOOLBAR_HEIGHT);
    assert_eq!(look.place.top(), px(8.0));
    assert_eq!(look.room.width - look.place.right(), px(8.0));

    let press = native.pressed.borrow().clone().unwrap();
    press.unbounded_send(()).unwrap();
    cx.run_until_parked();
    assert_eq!(page.read_with(cx, |page, _| page.presses.get()), 1);

    change(&page, cx, |page| page.label = "Show details");
    let label = native
        .shown
        .borrow()
        .as_ref()
        .map(|look| look.label.clone());
    assert_eq!(label.as_deref(), Some("Show details"));
}

// Failure cases: it lies over a dialog, comes back while that is still fading, never comes back,
// or outlives its page.
#[gpui::test]
fn it_leaves_while_something_covers_it(cx: &mut TestAppContext) {
    let (page, native, cx) = open(cx);
    let shown = || native.shown.borrow().is_some();
    cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog.title("A question")));
    cx.run_until_parked();
    assert!(!shown(), "covered");
    cx.update(|window, cx| window.close_dialog(cx));
    cx.run_until_parked();
    assert!(!shown(), "what covered it is on its way out");
    cx.executor().advance_clock(GLASS_BOX_REST * 2);
    cx.run_until_parked();
    assert!(shown(), "back again");
    change(&page, cx, |page| page.gone = true);
    assert!(!shown(), "the page went on without it");
    assert!(native.pressed.borrow().is_none());
}
