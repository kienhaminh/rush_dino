use super::*;

// Failure cases: a selection over many lines is drawn as one box between its two ends, or not at
// all once an end has scrolled away; a selection within a line covers the lines around it.
#[test]
fn a_selection_covers_the_lines_between_its_ends() {
    let words = Bounds::new(point(px(10.0), px(100.0)), size(px(200.0), px(60.0)));
    let line = px(20.0);
    let rect = |left: f32, top: f32, right: f32, bottom: f32| {
        Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
    };
    let at = |x: f32, y: f32| Some(point(px(x), px(y)));
    let lines = |start, end| selected_lines((start, end), line, words, words);

    assert_eq!(
        lines(at(30.0, 100.0), at(80.0, 100.0)),
        [rect(30.0, 100.0, 80.0, 120.0)]
    );
    assert_eq!(
        lines(at(30.0, 100.0), at(80.0, 120.0)),
        [
            rect(30.0, 100.0, 210.0, 120.0),
            rect(10.0, 120.0, 80.0, 140.0)
        ]
    );
    assert_eq!(
        lines(at(30.0, 100.0), at(80.0, 140.0)),
        [
            rect(30.0, 100.0, 210.0, 120.0),
            rect(10.0, 120.0, 210.0, 140.0),
            rect(10.0, 140.0, 80.0, 160.0)
        ]
    );
    let all = lines(None, None);
    assert_eq!(all[0].top(), words.top());
    assert_eq!(all[2].bottom(), words.bottom());
}

#[cfg(all(feature = "visual-snapshot", not(target_os = "macos")))]
mod in_a_window {
    use gpui::{Modifiers, TestAppContext, VisualContext as _, VisualTestContext};
    use gpui_component::{Root, input::Textarea};

    use super::*;
    use crate::theme::EmbeddedField;

    /// A box to write in, as the chat's is, that counts how often it is drawn.
    struct Writing {
        field: Entity<TextareaState>,
        drawn: Rc<Cell<usize>>,
    }

    impl Render for Writing {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn.set(self.drawn.get() + 1);
            let frame = div()
                .w_full()
                .p_1p5()
                .child(Textarea::new(&self.field).appearance(false).bordered(false));
            EmbeddedField::new(frame, self.field.clone()).floating("writing-focus")
        }
    }

    struct Page {
        writing: Entity<Writing>,
        indent: Pixels,
        covered: bool,
        gone: bool,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let field = self.writing.read(cx).field.clone();
            div().size_full().relative().when(!self.gone, |page| {
                page.child(
                    div()
                        .absolute()
                        .left(self.indent)
                        .right(px(20.0))
                        .bottom(px(20.0))
                        .child(
                            GlassBox::new("box", self.writing.clone(), &field)
                                .covered(self.covered),
                        ),
                )
            })
        }
    }

    struct Trial<'a> {
        page: Entity<Page>,
        drawn: Rc<Cell<usize>>,
        cx: &'a mut VisualTestContext,
    }

    impl<'a> Trial<'a> {
        fn new(cx: &'a mut TestAppContext) -> Self {
            cx.update(|cx| {
                gpui_component::init(cx);
                crate::theme::init_theme(cx);
                cx.set_global(system::Pretended);
            });
            let drawn = Rc::new(Cell::new(0));
            let mut made = None;
            let (_, cx) = cx.add_window_view(|window, cx| {
                let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 6));
                field.update(cx, |field, cx| field.focus(window, cx));
                let writing = cx.new(|_| Writing {
                    field,
                    drawn: drawn.clone(),
                });
                let page = cx.new(|_| Page {
                    writing,
                    indent: px(20.0),
                    covered: false,
                    gone: false,
                });
                made = Some(page.clone());
                Root::new(page, window, cx)
            });
            cx.update(|window, _| window.activate_window());
            Self {
                page: made.unwrap(),
                drawn,
                cx,
            }
        }

        /// The display asks every window for some frames.
        fn frames(&mut self, count: usize) {
            for _ in 0..count {
                self.cx.run_until_parked();
                for window in self.cx.windows() {
                    window
                        .update(self.cx, |_, window, cx| window.simulate_next_frame(cx))
                        .unwrap();
                }
            }
            self.cx.run_until_parked();
        }

        fn rest(&mut self) {
            self.frames(4);
            self.cx.executor().advance_clock(GLASS_BOX_REST * 2);
            self.frames(8);
        }

        fn draws_in(&mut self, frames: usize) -> usize {
            let before = self.drawn.get();
            self.frames(frames);
            self.drawn.get() - before
        }

        fn pane(&mut self) -> Option<(AnyWindowHandle, Entity<Pane>)> {
            let page = self.cx.window_handle();
            let pane = self.cx.windows().into_iter().find(|w| *w != page)?;
            let shown = self
                .cx
                .read(|cx| cx.global::<Panes>().0.get(&pane.window_id()).cloned());
            Some((pane, shown?.upgrade()?))
        }

        /// Whether the box is seen on the glass, and what the glass is cut to.
        fn glass(&mut self) -> Option<Bounds<Pixels>> {
            let (_, pane) = self.pane()?;
            self.cx.read(|cx| {
                let pane = pane.read(cx);
                pane.shown.then_some(pane.cut?.0)
            })
        }

        fn change(&mut self, change: impl FnOnce(&mut Page)) {
            self.page.clone().update(self.cx, |page, cx| {
                change(page);
                cx.notify();
            });
        }
    }

    // Failure cases: the box never reaches the glass; it is cut to another place than the one it
    // has in the page; what is typed does not arrive, or the caret stays behind; two windows that
    // draw one field keep asking each other to draw it again.
    #[gpui::test]
    fn the_box_stands_on_glass_and_is_written_in_from_the_page(cx: &mut TestAppContext) {
        let mut trial = Trial::new(cx);
        trial.frames(3);
        assert_eq!(trial.glass(), None, "the page is still arriving");
        trial.rest();
        let first = trial.glass().expect("the box is on the glass");
        assert_eq!(first.left(), px(20.0));

        trial.cx.simulate_input("xin chào");
        trial.frames(4);
        let (_, pane) = trial.pane().unwrap();
        let (text, caret) = trial.cx.read(|cx| {
            let pane = pane.read(cx);
            let field = pane.field.read(cx);
            (field.value().to_string(), pane.caret.0)
        });
        assert_eq!(text, "xin chào");
        assert_eq!(caret, text.len());

        trial.frames(4);
        assert_eq!(trial.draws_in(20), 0, "drawn again with nothing new");

        // A second line makes it taller, on the glass all the same.
        trial.cx.simulate_input("\n\n");
        trial.frames(6);
        let grown = trial.glass().expect("it stays on the glass");
        assert!(grown.size.height > first.size.height, "{grown:?} {first:?}");
        assert_eq!(grown.bottom(), first.bottom());
    }

    // Failure cases: the glass lies over a dialog, or stays where the box was while a panel moves
    // it, or never comes back; the pointer over the box wakes nothing on the glass; the clear
    // window outlives the page.
    #[gpui::test]
    fn the_box_leaves_the_glass_while_the_page_changes_around_it(cx: &mut TestAppContext) {
        let mut trial = Trial::new(cx);
        trial.rest();
        assert!(trial.glass().is_some());

        trial.change(|page| page.covered = true);
        trial.frames(4);
        assert_eq!(trial.glass(), None, "covered");
        trial.rest();
        assert_eq!(trial.glass(), None, "still covered");
        trial.change(|page| page.covered = false);
        trial.frames(4);
        assert_eq!(trial.glass(), None, "what covered it is on its way out");
        trial.rest();
        assert!(trial.glass().is_some(), "back again");

        // To a place that falls between two pixels, where both windows still have to agree.
        trial.change(|page| page.indent = px(60.37));
        trial.frames(4);
        assert_eq!(trial.glass(), None, "moved");
        trial.rest();
        let left = trial.glass().unwrap().left();
        assert!((left - px(60.37)).abs() < px(0.5), "{left:?}");
        trial.cx.simulate_input("a");
        trial.frames(4);
        assert_eq!(trial.draws_in(20), 0, "drawn again with nothing new");

        let over = trial.glass().unwrap().center();
        trial
            .cx
            .simulate_mouse_move(over, None, Modifiers::default());
        trial.frames(2);
        let (pane, _) = trial.pane().unwrap();
        let pointer = pane.update(trial.cx, |_, window, _| window.mouse_position());
        assert_eq!(pointer.unwrap(), over);

        trial.change(|page| page.gone = true);
        trial.frames(4);
        assert!(trial.pane().is_none(), "the clear window is still there");
    }
}
