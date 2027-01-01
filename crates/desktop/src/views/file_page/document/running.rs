//! The web view a page runs in, inside the file page.

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyElement, Context, IntoElement as _, NativeView, ParentElement as _, Styled as _, Window, div,
};
use objc2::MainThreadMarker;
use objc2_web_kit::WKContentRuleList;

use super::super::{FilePage, keep_app_keys, spawn_api};
use crate::client::PageHost;
use crate::runtime::sandbox::{self, PageEvent, PageSource, WebPage};
use crate::theme::ActiveRushTheme as _;

pub(super) struct Running {
    /// The page as an element of the window. It lets go of the view before the page ends.
    view: NativeView,
    page: WebPage,
    host: PageHost,
    /// The text it runs.
    shown: Option<String>,
}

impl Running {
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn shown(&self) -> Option<String> {
        self.shown.clone()
    }

    pub(super) fn quiet(&self, quiet: bool) {
        self.page.quiet(quiet);
    }
}

impl FilePage {
    /// The page that runs `text` on the screen as a PDF, in the state the user brought it to.
    pub(super) fn running_sheet(
        &self,
        text: &str,
    ) -> Option<impl Future<Output = Result<Vec<u8>, String>> + use<>> {
        let state = &self.document.page;
        let running = state.running.as_ref().filter(|_| state.shows_running())?;
        if running.shown.as_deref() != Some(text) {
            return None;
        }
        let (send, sheet) = oneshot::channel();
        running.page.sheet(MainThreadMarker::new()?, move |pdf| {
            let _ = send.send(pdf);
        });
        Some(async move {
            sheet
                .await
                .unwrap_or_else(|_| Err("the page was closed".to_owned()))
        })
    }

    /// The files the page asked for while it ran here.
    pub(super) fn asked_for(&self) -> Vec<String> {
        let running = self.document.page.running.as_ref();
        running.map_or_else(Vec::new, |running| running.page.files())
    }

    pub(super) fn render_running(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dark = cx.rush_theme().is_dark;
        let input = self.document.input.clone()?;
        let state = &mut self.document.page;
        let Some(running) = &mut state.running else {
            self.start_running(window, cx);
            return Some(div().size_full().into_any_element());
        };
        let text = match &state.earlier {
            Some(earlier) => earlier.text.clone(),
            None => input.read(cx).value().to_string(),
        };
        running.page.set_dark(dark);
        running.page.quiet(false);
        if running.shown.as_ref() != Some(&text) {
            running.host.earlier(state.earlier.is_some());
            running.page.show(&text);
            running.shown = Some(text);
        }
        Some(
            div()
                .size_full()
                .child(running.view.clone())
                .into_any_element(),
        )
    }

    fn start_running(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(api), Some(mtm)) = (self.api(cx), MainThreadMarker::new()) else {
            return;
        };
        if std::mem::replace(&mut self.document.page.starting, true) {
            return;
        }
        let runtime = self.app_state.read(cx).runtime().handle().clone();
        let host = api.space_page_host(&self.space_id, &self.path, runtime);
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
                this.document.page.starting = false;
                let started = host
                    .map_err(|e| e.message)
                    .and_then(|host| Ok((host, rules?)))
                    .and_then(|(host, rules)| Self::run_page(host, &rules, mtm, window, cx));
                match started {
                    Ok(running) => this.document.page.running = Some(running),
                    Err(error) => {
                        this.document.page.failed =
                            Some(format!("This page could not start: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_page(
        host: PageHost,
        rules: &WKContentRuleList,
        mtm: MainThreadMarker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Running, String> {
        let (tell, mut told) = mpsc::unbounded();
        let page = WebPage::new(
            PageSource::page(host.clone()),
            (960., 640.),
            rules,
            move |event| {
                let _ = tell.unbounded_send(event);
            },
            mtm,
        );
        let view = page.attach(window, cx).map_err(|e| e.to_string())?;
        keep_app_keys(&view);
        view.set_background(gpui::white(), cx);
        cx.spawn(async move |this, cx| {
            // Ends with the page, which holds the other end.
            while let Some(event) = told.next().await {
                if this
                    .update(cx, |this, cx| this.page_said(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Ok(Running {
            view,
            page,
            host,
            shown: None,
        })
    }

    fn page_said(&mut self, event: PageEvent, cx: &mut Context<Self>) {
        let state = &mut self.document.page;
        match event {
            PageEvent::Loaded => {}
            PageEvent::Started => {
                state.problems.clear();
                state.problems_hidden = false;
                cx.notify();
            }
            PageEvent::Problem(problem) => {
                state.told(problem);
                cx.notify();
            }
            PageEvent::Stopped => {
                state.running = None;
                state.failed = Some("This page stopped working.".to_owned());
                cx.notify();
            }
            PageEvent::Link(url) => crate::views::links::open_message_link(&url, cx),
            PageEvent::File(path) => self.open_linked(&path, &path, cx),
            PageEvent::Board(_) => {}
        }
    }

    /// The file at `path` changed, which the page may have loaded or keep its data in.
    pub(in super::super) fn page_file_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(running) = &self.document.page.running else {
            return;
        };
        if path != running.host.data_file() {
            running.page.file_changed(path);
            return;
        }
        let host = running.host.clone();
        let path_epoch = self.path_epoch;
        spawn_api(
            &self.app_state,
            cx,
            async move { host.changed().await },
            move |this, changes, _| {
                let state = &mut this.document.page;
                match (changes, &state.running) {
                    _ if this.path_epoch != path_epoch => {}
                    (Ok(Some(changes)), Some(running)) => running.page.data_changed(&changes),
                    (Err(problem), _) => state.told(problem),
                    _ => {}
                }
            },
        );
    }
}
