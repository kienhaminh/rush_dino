//! A deck shown to an audience: a window of its own over a whole display, with nothing in it but
//! the slide. It runs the slides as they were when it began, so nobody sees them being edited.
//! The file page goes along with it, and so shows the speaker the notes of the slide; a slide
//! picked there is shown next.
use std::collections::BTreeSet;
use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, WeakEntity, Window,
    WindowBounds, WindowOptions, black, div, prelude::FluentBuilder as _, white,
};
use gpui_component::Disableable as _;
use gpui_kit_assets::IconName as KitIcon;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::NSCursor;
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, ns_string};
use serde_json::{Value, json};

use super::FilePage;
use super::deck::turn_by;
use super::running::Web;
use crate::app_menu::{CloseWindow, EndShow, SHOW};
use crate::client::PageFiles;
use crate::models::canvas::board::{Command, Said};
use crate::models::canvas::markup;
use crate::models::spaces::file_name;
use crate::theme::TypeScale as _;
use crate::theme::{ActiveRushTheme as _, TYPE_BODY, toolbar_button};
use crate::web_page::{PageEvent, encoded};

/// How often the slide is asked whether it is there, and how often it may leave that open. Out of
/// sight it may take its time.
const HEARTBEAT: Duration = Duration::from_secs(2);
const SILENCES: u32 = 4;
const SILENCES_UNSEEN: u32 = 15;

/// A slide as it was when the show began.
pub(super) struct Shown {
    path: String,
    /// The host its page is served from, which makes it an origin of its own.
    host: String,
    /// What runs, or what is said in its place.
    page: Result<String, String>,
    width: f64,
    height: f64,
}

pub(super) struct Show {
    /// The file page the show began in, and the slide it was on when last looked at.
    from: WeakEntity<FilePage>,
    from_at: Option<String>,
    files: PageFiles,
    slides: Vec<Shown>,
    at: usize,
    web: Option<Web>,
    /// The board's script is there to be told things.
    ready: bool,
    /// How often it was asked whether it is there since it last said anything.
    silent: u32,
    /// Slides one of whose scripts never ended.
    stuck: BTreeSet<usize>,
    failed: Option<String>,
    focus: FocusHandle,
    _awake: Awake,
}

/// Keeps the display on for as long as it lives.
struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Awake {
    fn new() -> Self {
        let options =
            NSActivityOptions::UserInitiated | NSActivityOptions::IdleDisplaySleepDisabled;
        let info = NSProcessInfo::processInfo();
        Self(info.beginActivityWithOptions_reason(options, ns_string!("Showing slides")))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: what `beginActivityWithOptions_reason` answered, ended once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

impl FilePage {
    pub(super) fn is_presenting(&self) -> bool {
        let show = self.canvas_editor.slides.show.as_ref();
        show.is_some_and(|(show, _)| show.upgrade().is_some())
    }

    /// Starts the show, or ends the one that runs.
    pub(super) fn show_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.is_deck() || !self.live.runs() {
            return None;
        }
        let button = toolbar_button("deck-present", cx.rush_theme());
        if self.is_presenting() {
            let button = button.icon(KitIcon::Square).label("End show");
            return Some(
                button
                    .on_click(cx.listener(|this, _, _, cx| this.end_show(cx)))
                    .into_any_element(),
            );
        }
        let read = self
            .canvas
            .placed()
            .iter()
            .all(|one| self.is_frame_read(one));
        Some(
            button
                .icon(KitIcon::Play)
                .label("Present")
                .disabled(!read || self.slides_shown().is_empty())
                .on_click(cx.listener(|this, _, window, cx| this.present(window, cx)))
                .into_any_element(),
        )
    }

    fn end_show(&mut self, cx: &mut Context<Self>) {
        if let Some((_, window)) = self.canvas_editor.slides.show.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Shows the deck from the slide on the stage, on another display if there is one.
    pub(super) fn present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_presenting() {
            return;
        }
        let slides = self.slides_to_show();
        let files = self.api(cx).map(|api| api.canvas_files(&self.space_id));
        let (Some(Ok(files)), false) = (files, slides.is_empty()) else {
            return;
        };
        // From the next one that is shown, when that on the stage is skipped.
        let now = self.canvas.slide_number().unwrap_or(0);
        let after: BTreeSet<_> = self.canvas.slides()[now..]
            .iter()
            .map(|slide| &slide.path)
            .collect();
        let at = slides.iter().position(|one| after.contains(&one.path));

        let here = window.display(cx);
        let there = cx
            .displays()
            .into_iter()
            .find(|one| here.as_ref().is_some_and(|here| one.id() != here.id()))
            .or(here);
        let options = WindowOptions {
            window_bounds: there
                .as_ref()
                .map(|display| WindowBounds::Windowed(display.bounds())),
            display_id: there.map(|display| display.id()),
            app_id: Some(crate::macos_app::APP_BUNDLE_ID.to_owned()),
            titlebar: None,
            is_movable: false,
            ..WindowOptions::default()
        };
        let (from, from_at) = (cx.entity(), self.canvas.slide.clone());
        let back = window.window_handle();
        let opened = cx.open_window(options, |window, cx| {
            window.toggle_simple_fullscreen();
            cx.new(|cx| {
                // The speaker is back where the show began.
                cx.on_release(move |show: &mut Show, cx| {
                    let _ = back.update(cx, |_, window, _| window.activate_window());
                    let _ = show.from.update(cx, |page, cx| {
                        page.quiet_stage(false);
                        cx.notify();
                    });
                })
                .detach();
                let mut show = Show::new(&from, files, slides, window, cx);
                show.from_at = from_at;
                show.at = at.unwrap_or(0);
                show
            })
        });
        match opened.and_then(|window| Ok((window.entity(cx)?.downgrade(), window.into()))) {
            Ok(show) => {
                self.canvas_editor.slides.show = Some(show);
                self.quiet_stage(true);
            }
            Err(error) => {
                self.canvas_editor.error = Some(format!("The slides could not be shown: {error}"));
            }
        }
        cx.notify();
    }

    /// What a slide plays is heard once, from the show.
    fn quiet_stage(&self, quiet: bool) {
        if let Some(web) = &self.live.web {
            web.page.quiet(quiet);
        }
    }

    fn slides_to_show(&self) -> Vec<Shown> {
        let shown: BTreeSet<_> = self.slides_shown().into_iter().map(|(ix, _)| ix).collect();
        let slides = self.canvas.placed().into_iter().enumerate();
        slides
            .filter(|(ix, _)| shown.contains(ix))
            .map(|(_, placed)| Shown {
                page: self
                    .canvas_source(&placed.frame.path)
                    .map(|text| markup::running(text, placed.frame.kind))
                    .map_err(|_| "This slide cannot be shown.".to_owned()),
                path: placed.frame.path,
                host: uuid::Uuid::new_v4().to_string(),
                width: placed.size.width,
                height: placed.size.height,
            })
            .collect()
    }
}

impl Show {
    fn new(
        from: &Entity<FilePage>,
        files: PageFiles,
        slides: Vec<Shown>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(from, |this, from, cx| this.follow(&from, cx))
            .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(HEARTBEAT).await;
                let beat = this.update_in(cx, |this, window, cx| this.beat(window, cx));
                if beat.is_err() {
                    return;
                }
            }
        })
        .detach();
        let mut show = Self {
            from: from.downgrade(),
            from_at: None,
            files,
            slides,
            at: 0,
            web: None,
            ready: false,
            silent: 0,
            stuck: BTreeSet::new(),
            failed: None,
            focus,
            _awake: Awake::new(),
        };
        show.start(window, cx);
        show
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.web = None;
        self.ready = false;
        self.silent = 0;
        let started = |this: &mut Self,
                       web: Result<Web, String>,
                       window: &mut Window,
                       cx: &mut Context<Self>| {
            match web {
                Ok(web) => {
                    web.keep_action::<EndShow>();
                    for slide in &this.slides {
                        if let Ok(text) = &slide.page {
                            web.page.serve(&slide.host, &slide.path, text.as_bytes());
                        }
                    }
                    web.focus(window, cx);
                    this.web = Some(web);
                }
                Err(error) => {
                    this.failed = Some(format!("The slides could not start: {error}"));
                }
            }
            cx.notify();
        };
        Web::start(
            self.files.clone(),
            black(),
            window,
            cx,
            Self::heard,
            started,
        );
    }

    /// Puts the slide on the screen. The one before stays until this one has loaded.
    fn put(&mut self, cx: &mut Context<Self>) {
        // It comes back with the mouse.
        NSCursor::setHiddenUntilMouseMoves(true);
        let slide = &self.slides[self.at];
        let note = if self.stuck.contains(&self.at) {
            Some("One of the scripts of this slide never ends.")
        } else {
            slide.page.as_ref().err().map(String::as_str)
        };
        if let Some(web) = self.web.as_ref().filter(|_| self.ready) {
            web.page.run(&format!("board.sync({})", slide.said(note)));
        }
        let (path, from, show) = (slide.path.clone(), self.from.clone(), cx.entity());
        cx.defer(move |cx| {
            let now = from.update(cx, |page, cx| {
                page.show_slide(path, cx);
                page.canvas.slide.clone()
            });
            if let Ok(now) = now {
                show.update(cx, |show, _| show.from_at = now);
            }
        });
    }

    /// The user picked another slide in the file page.
    fn follow(&mut self, from: &Entity<FilePage>, cx: &mut Context<Self>) {
        let now = from.read(cx).canvas.slide.clone();
        if now == self.from_at {
            return;
        }
        let mut slides = self.slides.iter();
        let to = slides.position(|slide| Some(&slide.path) == now.as_ref());
        self.from_at = now;
        if let Some(to) = to.filter(|to| *to != self.at) {
            self.at = to;
            self.put(cx);
        }
    }

    fn turn(&mut self, to: Command, window: &mut Window, cx: &mut Context<Self>) {
        if to == Command::End {
            window.remove_window();
        } else if let Some(at) = to.turn(self.at, self.slides.len()) {
            self.at = at;
            self.put(cx);
        }
    }

    fn heard(&mut self, event: PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PageEvent::Board(said) => {
                self.silent = 0;
                match serde_json::from_str(&said) {
                    Ok(Said::Ready) => {
                        self.ready = true;
                        self.put(cx);
                    }
                    Ok(Said::Command { name }) => self.turn(name, window, cx),
                    Ok(Said::Link { url }) => crate::views::links::open_message_link(&url, cx),
                    // A link from slide to slide. Other files stay out of the show.
                    Ok(Said::Open { path }) => {
                        if let Some(at) = self.slides.iter().position(|slide| slide.path == path) {
                            self.at = at;
                            self.put(cx);
                        }
                    }
                    _ => {}
                }
            }
            PageEvent::Stopped => self.stopped(window, cx),
            _ => {}
        }
    }

    /// Asks the slide whether it is there.
    fn beat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready {
            return;
        }
        let most = if window.is_visible() {
            SILENCES
        } else {
            SILENCES_UNSEEN
        };
        if self.silent >= most {
            return self.stopped(window, cx);
        }
        self.silent += 1;
        if let Some(web) = &self.web {
            web.page.run("board.ping({})");
        }
    }

    /// The slide holds up everything, or took its process with it. The show goes on without it.
    fn stopped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stuck.insert(self.at);
        self.start(window, cx);
        cx.notify();
    }
}

impl Shown {
    fn said(&self, note: Option<&str>) -> Value {
        json!({
            "as": "show",
            "fit": true,
            "frames": [{
                "path": self.path,
                "name": file_name(&self.path),
                "x": 0,
                "y": 0,
                "w": self.width,
                "h": self.height,
                "html": true,
                "note": note,
                "rev": 1,
                "look": 1,
                "url": format!("rushpage://{}/{}", self.host, encoded(&self.path)),
            }],
        })
    }
}

impl Render for Show {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(black())
            .track_focus(&self.focus)
            .key_context(SHOW)
            .on_action(cx.listener(|this, _: &EndShow, window, cx| {
                this.turn(Command::End, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                this.turn(Command::End, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let to = match key {
                    "space" if event.keystroke.modifiers.shift => Some(Command::Previous),
                    "space" | "enter" => Some(Command::Next),
                    "backspace" => Some(Command::Previous),
                    _ => turn_by(key),
                };
                if let Some(to) = to.filter(|_| !event.keystroke.modifiers.platform) {
                    cx.stop_propagation();
                    this.turn(to, window, cx);
                }
            }))
            .when_some(self.failed.clone(), |show, failed| {
                show.child(
                    div()
                        .type_size(TYPE_BODY)
                        .text_color(white())
                        .child(format!("{failed} Press Esc to end.")),
                )
            })
            .children(
                self.web
                    .as_ref()
                    .map(|web| div().size_full().child(web.view())),
            )
    }
}
