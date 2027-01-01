//! The web view a canvas's frames run in: the board of the file page, and a deck's show.

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{Action, Context, Focusable as _, Hsla, NativeView, Window};
use objc2::MainThreadMarker;
use objc2_web_kit::WKContentRuleList;

use super::super::keep_app_keys;
use super::FilePage;
use crate::client::PageFiles;
use crate::runtime::sandbox::{self, PageEvent, WebPage};
use crate::theme::ActiveRushTheme as _;

pub(super) struct Web {
    /// The board as an element of the window. It lets go of the view before the page ends.
    view: NativeView,
    pub(super) page: WebPage,
    ground: Hsla,
}

impl Web {
    /// Starts a board in `window`, whose frames load `files`. `heard` hears what it says, and
    /// `then` gets it, or why there is none.
    pub(super) fn start<T: 'static>(
        files: PageFiles,
        ground: Hsla,
        window: &mut Window,
        cx: &mut Context<T>,
        heard: fn(&mut T, PageEvent, &mut Window, &mut Context<T>),
        then: impl FnOnce(&mut T, Result<Self, String>, &mut Window, &mut Context<T>) + 'static,
    ) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let (ready, rules) = oneshot::channel();
        sandbox::with_rules(mtm, move |result| {
            let _ = ready.send(result);
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rules) = rules.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let web = rules
                    .and_then(|rules| Self::run(files, ground, &rules, mtm, heard, window, cx));
                then(this, web, window, cx);
            });
        })
        .detach();
    }

    fn run<T: 'static>(
        files: PageFiles,
        ground: Hsla,
        rules: &WKContentRuleList,
        mtm: MainThreadMarker,
        heard: fn(&mut T, PageEvent, &mut Window, &mut Context<T>),
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Result<Self, String> {
        let (tell, mut told) = mpsc::unbounded();
        let page = WebPage::board(
            files,
            rules,
            move |event| {
                let _ = tell.unbounded_send(event);
            },
            mtm,
        );
        // A design looks the same to everyone, whatever the app's theme.
        page.set_dark(false);
        let view = page.attach(window, cx).map_err(|e| e.to_string())?;
        keep_app_keys(&view);
        view.set_background(ground, cx);
        cx.spawn_in(window, async move |this, cx| {
            // Ends with the page, which holds the other end.
            while let Some(event) = told.next().await {
                let heard = this.update_in(cx, |this, window, cx| heard(this, event, window, cx));
                if heard.is_err() {
                    break;
                }
            }
        })
        .detach();
        Ok(Self { view, page, ground })
    }

    pub(super) fn view(&self) -> NativeView {
        self.view.clone()
    }

    /// The keys of an action stay the app's, whatever the frames do with theirs.
    pub(super) fn keep_action<A: Action>(&self) {
        self.view.reserve_action::<A>();
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut gpui::App) {
        window.focus(&self.view.focus_handle(cx), cx);
    }
}

impl FilePage {
    /// The board as an element, or nothing while it starts.
    pub(super) fn board_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<NativeView> {
        let ground = cx.rush_theme().sunken;
        let Some(web) = &mut self.live.web else {
            self.start_board(ground, window, cx);
            return None;
        };
        if web.ground != ground {
            web.ground = ground;
            web.view.set_background(ground, cx);
        }
        Some(web.view())
    }

    fn start_board(&mut self, ground: Hsla, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else {
            return;
        };
        if std::mem::replace(&mut self.live.starting, true) {
            return;
        }
        // Frames load any file of the Space, as pages do.
        let files = match api.canvas_files(&self.space_id) {
            Ok(files) => files,
            Err(error) => return self.board_failed(&error.message, cx),
        };
        let path_epoch = self.path_epoch;
        Web::start(
            files,
            ground,
            window,
            cx,
            Self::board_event,
            move |this, web, _, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.live.starting = false;
                match web {
                    Ok(web) => this.live.web = Some(web),
                    Err(error) => this.board_failed(&error, cx),
                }
                cx.notify();
            },
        );
    }

    fn board_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        self.live.starting = false;
        self.live.failed = Some(format!(
            "The frames could not start, so they are shown as pictures: {error}"
        ));
        self.draw_next(cx);
        cx.notify();
    }

    fn board_event(&mut self, event: PageEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event {
            PageEvent::Board(said) => {
                if let Ok(said) = serde_json::from_str(&said) {
                    self.board_said(said, cx);
                }
            }
            PageEvent::Problem(problem) => {
                // A frame is called by its name in the canvas.
                let own = problem.strip_prefix(&format!("{}/", self.path));
                self.live.problem(own.unwrap_or(&problem).to_owned());
                cx.notify();
            }
            PageEvent::Stopped => self.board_stopped(cx),
            // Links reach the board, which knows the frames.
            PageEvent::Started | PageEvent::Loaded | PageEvent::Link(_) | PageEvent::File(_) => {}
        }
    }
}
