//! The web view a page runs in, inside the file page.

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyElement, Context, IntoElement as _, NativeView, ParentElement as _, Styled as _, Window, div,
};
use objc2::MainThreadMarker;
use objc2_web_kit::WKContentRuleList;

use super::super::FilePage;
use crate::app_menu::{CloseWindow, Hide, Minimize, Quit};
use crate::client::PageFiles;
use crate::models::spaces::{file_name, is_page, parent_path};
use crate::theme::ActiveRushTheme as _;
use crate::web_page::{self, PageEvent, WebPage};

pub(super) struct Running {
    /// The page as an element of the window. It lets go of the view before the page ends.
    view: NativeView,
    page: WebPage,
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
            state.problems.clear();
            state.problems_hidden = false;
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
        let files = api.space_page_files(&self.space_id, &self.path);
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
                this.document.page.starting = false;
                let started = files
                    .map_err(|e| e.message)
                    .and_then(|files| Ok((files, rules?)))
                    .and_then(|(files, rules)| this.run_page(files, &rules, mtm, window, cx));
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
        &self,
        files: PageFiles,
        rules: &WKContentRuleList,
        mtm: MainThreadMarker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Running, String> {
        let (tell, mut told) = mpsc::unbounded();
        let page = WebPage::new(
            files,
            file_name(&self.path),
            (960., 640.),
            rules,
            move |event| {
                let _ = tell.unbounded_send(event);
            },
            mtm,
        );
        let view = page.attach(window, cx).map_err(|e| e.to_string())?;
        // Whatever the page does with its keys, these stay the app's.
        view.reserve_action::<CloseWindow>();
        view.reserve_action::<Quit>();
        view.reserve_action::<Hide>();
        view.reserve_action::<Minimize>();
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
            shown: None,
        })
    }

    fn page_said(&mut self, event: PageEvent, cx: &mut Context<Self>) {
        let state = &mut self.document.page;
        match event {
            PageEvent::Loaded => {}
            PageEvent::Problem(problem) => {
                if !state.problems.contains(&problem) {
                    state.problems.push(problem);
                    cx.notify();
                }
            }
            PageEvent::Stopped => {
                state.running = None;
                state.failed = Some("This page stopped working.".to_owned());
                cx.notify();
            }
            PageEvent::Link(url) => crate::views::links::open_message_link(&url, cx),
            PageEvent::Page(path) => {
                let folder = parent_path(&self.path);
                let path = match folder {
                    "" => path,
                    folder => format!("{folder}/{path}"),
                };
                let there = self
                    .api(cx)
                    .and_then(|api| api.local_space_path(&self.space_id, &path).ok())
                    .is_some_and(|file| file.is_file());
                if there && is_page(&path) {
                    let space_id = self.space_id.clone();
                    self.app_state
                        .update(cx, |state, cx| state.open_file(&space_id, &path, cx));
                }
            }
        }
    }
}
