//! The web view a canvas's frames run in, inside the file page.

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{Context, Focusable as _, Hsla, NativeView, Window};
use objc2::MainThreadMarker;
use objc2_web_kit::WKContentRuleList;

use super::FilePage;
use crate::app_menu::{CloseWindow, Hide, Minimize, Quit};
use crate::client::PageFiles;
use crate::theme::ActiveRushTheme as _;
use crate::web_page::{self, PageEvent, WebPage};

pub(super) struct Web {
    /// The board as an element of the window. It lets go of the view before the page ends.
    view: NativeView,
    pub(super) page: WebPage,
    ground: Hsla,
}

impl Web {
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
            self.start_board(window, cx);
            return None;
        };
        if web.ground != ground {
            web.ground = ground;
            web.view.set_background(ground, cx);
        }
        Some(web.view.clone())
    }

    fn start_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(api), Some(mtm)) = (self.api(cx), MainThreadMarker::new()) else {
            return;
        };
        if std::mem::replace(&mut self.live.starting, true) {
            return;
        }
        // Frames load what is in the canvas, wherever in it they lie.
        let files = api.space_page_files(&self.space_id, &format!("{}/x", self.path));
        let (ready, rules) = oneshot::channel();
        web_page::with_rules(mtm, move |result| {
            let _ = ready.send(result);
        });
        let path_epoch = self.path_epoch;
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rules) = rules.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.live.starting = false;
                let started = files
                    .map_err(|e| e.message)
                    .and_then(|files| Ok((files, rules?)))
                    .and_then(|(files, rules)| Self::run_board(files, &rules, mtm, window, cx));
                match started {
                    Ok(web) => this.live.web = Some(web),
                    Err(error) => {
                        this.live.failed = Some(format!(
                            "The frames could not start, so they are shown as pictures: {error}"
                        ));
                        this.draw_next(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_board(
        files: PageFiles,
        rules: &WKContentRuleList,
        mtm: MainThreadMarker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Web, String> {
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
        // Whatever a frame does with its keys, these stay the app's.
        view.reserve_action::<CloseWindow>();
        view.reserve_action::<Quit>();
        view.reserve_action::<Hide>();
        view.reserve_action::<Minimize>();
        let ground = cx.rush_theme().sunken;
        view.set_background(ground, cx);
        cx.spawn(async move |this, cx| {
            // Ends with the page, which holds the other end.
            while let Some(event) = told.next().await {
                if this
                    .update(cx, |this, cx| this.board_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Ok(Web { view, page, ground })
    }

    fn board_event(&mut self, event: PageEvent, cx: &mut Context<Self>) {
        match event {
            PageEvent::Board(said) => {
                if let Ok(said) = serde_json::from_str(&said) {
                    self.board_said(said, cx);
                }
            }
            PageEvent::Problem(problem) => {
                self.live.problem(problem);
                cx.notify();
            }
            PageEvent::Stopped => self.board_stopped(cx),
            // Links reach the board, which knows the frames.
            PageEvent::Loaded | PageEvent::Link(_) | PageEvent::File(_) => {}
        }
    }
}
