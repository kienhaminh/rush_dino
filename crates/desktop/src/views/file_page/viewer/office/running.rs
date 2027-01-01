//! The web view an Office file's pages are in, inside the file page.

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyElement, Context, Hsla, IntoElement as _, NativeView, ParentElement as _, Styled as _,
    Window, div,
};
use objc2::MainThreadMarker;
use objc2_web_kit::WKContentRuleList;

use super::super::super::keep_app_keys;
use super::{FilePage, Said, Shown, Zoom};
use crate::runtime::sandbox::{self, PageEvent, WebPage, css};
use crate::theme::RushTheme;

#[derive(Default)]
pub(super) struct State {
    web: Option<Web>,
    starting: bool,
}

struct Web {
    /// The pages as an element of the window. It lets go of the view before they end.
    view: NativeView,
    page: WebPage,
    /// The sheet it shows, unless the file changed since.
    shown: Option<usize>,
    /// The sheet it showed last.
    last: Option<usize>,
    ground: Option<Hsla>,
}

impl State {
    pub(super) fn stale(&mut self) {
        if let Some(web) = &mut self.web {
            web.shown = None;
        }
    }

    pub(super) fn run(&self, script: &str) {
        if let Some(web) = &self.web {
            web.page.run(script);
        }
    }
}

impl FilePage {
    /// The file's pages as an element, or nothing while they start.
    pub(super) fn render_running_office(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Shown::Office(view) = &mut self.viewer.shown else {
            return None;
        };
        let Some(web) = &mut view.running.web else {
            self.start_office(window, cx);
            return None;
        };
        let ground = css(rush.sunken);
        if web.ground != Some(rush.sunken) {
            web.ground = Some(rush.sunken);
            web.view.set_background(rush.sunken, cx);
            web.page.run(&format!("office.ground(\"{ground}\")"));
        }
        if web.shown != Some(view.part) {
            let another = web.last != Some(view.part);
            let text = view.office.page(view.part, &ground, view.zoom);
            web.page.show_made(view.office.folder(), &text, another);
            (web.shown, web.last) = (Some(view.part), Some(view.part));
        }
        Some(div().size_full().child(web.view.clone()).into_any_element())
    }

    fn start_office(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Shown::Office(view), Some(mtm)) = (&mut self.viewer.shown, MainThreadMarker::new())
        else {
            return;
        };
        if std::mem::replace(&mut view.running.starting, true) {
            return;
        }
        let (ready, rules) = oneshot::channel();
        sandbox::with_rules(mtm, move |result| {
            let _ = ready.send(result);
        });
        let path_epoch = self.path_epoch;
        cx.spawn_in(window, async move |this, cx| {
            let Ok(rules) = rules.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                let started = rules.and_then(|rules| run_office(&rules, mtm, window, cx));
                let Shown::Office(view) = &mut this.viewer.shown else {
                    return;
                };
                view.running.starting = false;
                match started {
                    Ok(web) => view.running.web = Some(web),
                    Err(error) => this.office_failed(format!("Its pages could not start: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn office_failed(&mut self, error: String) {
        self.viewer.shown = Shown::Nothing;
        self.viewer.error = Some(error);
    }

    fn office_said(&mut self, event: PageEvent, cx: &mut Context<Self>) {
        match event {
            PageEvent::Board(said) => match serde_json::from_str(&said) {
                Ok(Said::At { page, pages }) => {
                    if let Shown::Office(view) = &mut self.viewer.shown {
                        view.at = (page, pages);
                        cx.notify();
                    }
                }
                Ok(Said::Zoom { by }) => {
                    let zoom = match by {
                        1 => Zoom::In,
                        -1 => Zoom::Out,
                        _ => Zoom::Fit,
                    };
                    self.zoom_view(zoom, cx);
                }
                Err(_) => {}
            },
            PageEvent::Link(url) => crate::views::links::open_message_link(&url, cx),
            PageEvent::File(path) => self.open_beside(&path, cx),
            PageEvent::Stopped => {
                self.office_failed("Its pages stopped working.".to_owned());
                cx.notify();
            }
            PageEvent::Started | PageEvent::Loaded | PageEvent::Problem(_) => {}
        }
    }
}

fn run_office(
    rules: &WKContentRuleList,
    mtm: MainThreadMarker,
    window: &mut Window,
    cx: &mut Context<FilePage>,
) -> Result<Web, String> {
    let (tell, mut told) = mpsc::unbounded();
    let page = WebPage::office(
        rules,
        move |event| {
            let _ = tell.unbounded_send(event);
        },
        mtm,
    );
    // Paper is white in the dark theme too; only the ground follows the app.
    page.set_dark(false);
    let view = page.attach(window, cx).map_err(|e| e.to_string())?;
    keep_app_keys(&view);
    cx.spawn(async move |this, cx| {
        // Ends with the page, which holds the other end.
        while let Some(event) = told.next().await {
            if this
                .update(cx, |this, cx| this.office_said(event, cx))
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
    Ok(Web {
        view,
        page,
        shown: None,
        last: None,
        ground: None,
    })
}
