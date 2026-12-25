//! A canvas that is a deck: one slide on the stage, all of them in a list at the left, and what
//! the speaker says under it. A slide is a frame, so everything else of a canvas goes for it too.
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Image, ImageFormat, InteractiveElement as _,
    IntoElement, MouseButton, ObjectFit, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, px, white,
};
use gpui_component::{
    Icon, h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use gpui_kit_assets::IconName;

use super::arrange::{Step, free_name};
use super::{FilePage, SIDEBAR_WIDTH, piece_id, spawn_api, vector_paint};
use crate::models::canvas::board::Command;
use crate::models::canvas::deck::{self, Slide};
use crate::models::canvas::{CanvasFrame, FrameDrawing, FrameImage, FrameSize, frame_key};
use crate::models::spaces::{FileKind, file_name};
use crate::theme::TypeScale as _;
use crate::theme::menu::{ContextMenu as _, Menu, MenuItem};
use crate::theme::{ICON_SM, RushTheme, TYPE_MICRO, growing_field};
use crate::views::chat::avatar::render_bot_avatar;
use crate::web_page::LookAt;

const THUMB_WIDTH: f32 = 176.0;
const NUMBER_WIDTH: f32 = 20.0;
/// Pictures of slides drawn at once.
const PICTURES_AT_ONCE: usize = 2;
/// A slide that goes on changing gets its next picture this much later.
const PICTURE_AGAIN: Duration = Duration::from_millis(400);
/// The notes are saved once the user has not typed for so long.
const NOTES_REST: Duration = Duration::from_millis(600);

/// A slide of the deck's own size. `%STYLE%` and `%BODY%` differ between the first and the rest.
const NEW_SLIDE: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<style>\n  body { margin: 0; width: %W%px; height: %H%px; box-sizing: border-box; padding: 120px 140px; \
display: flex; flex-direction: column; %STYLE%; background: #fff; color: #17181c; \
font: 40px/1.45 system-ui, sans-serif }\n  h1 { margin: 0; font-size: %SIZE%px; line-height: 1.1; \
letter-spacing: -0.02em }\n  p { margin: 0; color: #5b5e68 }\n</style>\n</head>\n<body>\n\
  <h1>%TITLE%</h1>\n  <p>%TEXT%</p>\n</body>\n</html>\n";

fn new_slide(size: FrameSize, first: bool) -> String {
    let (style, title_size, title, text) = if first {
        (
            "justify-content: center; gap: 32px",
            "128",
            "Title of the talk",
            "Who speaks, and when",
        )
    } else {
        ("gap: 56px", "80", "One idea", "What makes it true")
    };
    NEW_SLIDE
        .replace("%W%", &size.width.to_string())
        .replace("%H%", &size.height.to_string())
        .replace("%STYLE%", style)
        .replace("%SIZE%", title_size)
        .replace("%TITLE%", title)
        .replace("%TEXT%", text)
}

fn new_drawing(FrameSize { width, height }: FrameSize) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\">\n</svg>\n"
    )
}

/// The list of the slides on its way to the deck's file, and the pictures it shows them by.
#[derive(Default)]
pub(super) struct SlideList {
    /// What the file held before the changes that are not in it yet.
    before: Option<Vec<Slide>>,
    pub(super) saving: bool,
    /// The last save failed, so the next read tries once more.
    failed: bool,
    /// Goes up with every change of the notes.
    typed: u64,
    scroll: ScrollHandle,
    pictures: HashMap<String, Picture>,
    drawing: BTreeSet<String>,
    /// Pictures nothing shows any more, which hold memory of the window until it is told.
    replaced: Vec<Arc<Image>>,
    /// The deck as an audience sees it, while they do, and its window.
    #[cfg(target_os = "macos")]
    pub(super) show: Option<(
        gpui::WeakEntity<super::present::Show>,
        gpui::AnyWindowHandle,
    )>,
}

struct Picture {
    /// The page it was taken of, and how often that had changed.
    of: (String, u64),
    image: Option<Arc<Image>>,
}

impl SlideList {
    pub(super) fn is_changed(&self) -> bool {
        self.saving || self.before.is_some()
    }
}

/// The field for what the speaker says to a slide.
pub(super) struct Notes {
    field: Entity<TextareaState>,
    /// The slide they are of, and what the field was last given or gave.
    of: Option<String>,
    text: String,
    _changed: Subscription,
}

impl Notes {
    pub(super) fn new(
        kind: FileKind,
        window: &mut Window,
        cx: &mut Context<FilePage>,
    ) -> Option<Self> {
        if kind != FileKind::Slides {
            return None;
        }
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("Speaker notes")
        });
        let changed = cx.subscribe_in(&field, window, |this, field, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = field.read(cx).value().to_string();
                this.write_notes(text, cx);
            }
        });
        Some(Self {
            field,
            of: None,
            text: String::new(),
            _changed: changed,
        })
    }

    #[cfg(all(test, feature = "visual-snapshot"))]
    pub(super) fn field(&self) -> Entity<TextareaState> {
        self.field.clone()
    }
}

/// A slide on its way to another place in the list.
#[derive(Clone)]
struct Dragged {
    path: String,
    from: usize,
    image: Option<Arc<Image>>,
    height: f32,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(THUMB_WIDTH))
            .h(px(self.height))
            .overflow_hidden()
            .bg(white())
            .opacity(0.8)
            .children(self.image.clone().map(|image| img(image).size_full()))
    }
}

/// Where a key leads in the deck.
pub(super) fn turn_by(key: &str) -> Option<Command> {
    Some(match key {
        "up" | "left" | "pageup" => Command::Previous,
        "down" | "right" | "pagedown" => Command::Next,
        "home" => Command::First,
        "end" => Command::Last,
        _ => return None,
    })
}

/// A sentence about frames, said of slides.
fn of_slides(said: &str) -> String {
    [
        ("This frame", "This slide"),
        ("The frame", "The slide"),
        ("these frames", "these slides"),
        ("every frame", "every slide"),
        ("the frame", "the slide"),
        ("a frame", "a slide"),
        ("in the canvas", "in the deck"),
    ]
    .iter()
    .fold(said.to_owned(), |said, (frame, slide)| {
        said.replace(frame, slide)
    })
}

impl FilePage {
    pub(super) fn is_deck(&self) -> bool {
        self.kind == FileKind::Slides
    }

    /// What the canvas has to say, in the words of what is open.
    pub(super) fn said(&self, said: &str) -> String {
        if self.is_deck() {
            of_slides(said)
        } else {
            said.to_owned()
        }
    }

    // ---- The list ----

    /// The slides an audience gets to see, each with its place in the deck.
    pub(super) fn slides_shown(&self) -> Vec<(usize, String)> {
        let Some(deck) = self.canvas.deck() else {
            return Vec::new();
        };
        let slides = self.canvas.slides().iter().enumerate();
        slides
            .filter(|(_, slide)| !deck.slide(file_name(&slide.path)).is_some_and(|s| s.skip))
            .map(|(ix, slide)| (ix, slide.path.clone()))
            .collect()
    }

    fn slides_now(&self) -> Vec<Slide> {
        self.canvas
            .deck()
            .map(|deck| deck.slides.clone())
            .unwrap_or_default()
    }

    /// Changes the list by what differs between `from` and `to`, here at once and then in the
    /// file. Answers how to go back, when that was anything.
    pub(super) fn change_slides(
        &mut self,
        from: &[Slide],
        to: &[Slide],
        cx: &mut Context<Self>,
    ) -> Option<Step> {
        let detail = self.canvas.detail.as_mut()?;
        let held = detail.deck.as_mut()?;
        if let Some(problem) = &held.problem {
            self.canvas_editor.error =
                Some(format!("The list of slides stays as it is: {problem}"));
            cx.notify();
            return None;
        }
        let next = deck::changed(&held.slides, from, to);
        if next == held.slides {
            return None;
        }
        let before = std::mem::replace(&mut held.slides, next);
        detail.sort_slides();
        self.canvas_editor.slides.before.get_or_insert(before);
        self.canvas_editor.epoch += 1;
        self.save_slides(cx);
        cx.notify();
        Some(Step::Slides {
            from: to.to_vec(),
            to: from.to_vec(),
        })
    }

    /// Changes the list as a step of its own.
    fn set_slides(&mut self, to: &[Slide], cx: &mut Context<Self>) {
        let now = self.slides_now();
        if let Some(step) = self.change_slides(&now, to, cx) {
            self.canvas_editor.history.record(vec![step]);
        }
    }

    pub(super) fn unlist_slides(
        &mut self,
        gone: &[String],
        cx: &mut Context<Self>,
    ) -> Option<Step> {
        let now = self.slides_now();
        let mut left = now.clone();
        left.retain(|slide| !gone.iter().any(|path| file_name(path) == slide.file));
        self.change_slides(&now, &left, cx)
    }

    /// Writes into the file what changed in the list since it was last written.
    pub(super) fn save_slides(&mut self, cx: &mut Context<Self>) {
        let list = &mut self.canvas_editor.slides;
        if list.saving || list.before.is_none() || self.detached_reason.is_some() {
            return;
        }
        list.failed = false;
        #[cfg(feature = "visual-snapshot")]
        if self.canvas_editor.fixture {
            self.canvas_editor.slides.before = None;
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let list = &mut self.canvas_editor.slides;
        let Some(from) = list.before.take() else {
            return;
        };
        list.saving = true;
        let (kept, to) = (from.clone(), self.slides_now());
        let (space, path, epoch) = (self.space_id.clone(), self.path.clone(), self.path_epoch);
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_change_slides(&space, &path, (from, to)).await },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                this.canvas_editor.epoch += 1;
                let list = &mut this.canvas_editor.slides;
                list.saving = false;
                if let Err(err) = result {
                    // Nothing typed is lost: it goes with the next try.
                    list.before = Some(kept);
                    list.failed = true;
                    this.canvas_editor.error = Some(format!(
                        "Could not save the order and the notes of the slides: {}",
                        err.message
                    ));
                    this.stay();
                    return;
                }
                this.save_slides(cx);
                if this.canvas_editor.pending_selection.is_some() {
                    // A slide made meanwhile waits to be listed.
                    this.load_canvas(cx);
                }
                this.leave_if_saved(cx);
            },
        );
    }

    /// Tries once more what could not be saved.
    pub(super) fn save_slides_again(&mut self, cx: &mut Context<Self>) {
        if self.canvas_editor.slides.failed {
            self.canvas_editor.error = None;
            self.save_slides(cx);
        }
    }

    // ---- Slides ----

    /// Shows another slide of the deck.
    pub(super) fn turn_slide(&mut self, to: Command, cx: &mut Context<Self>) {
        let slides = self.canvas.slides();
        let now = self.canvas.slide_number().unwrap_or(0);
        if let Some(at) = to.turn(now, slides.len()) {
            let path = slides[at].path.clone();
            self.show_slide(path, cx);
        }
    }

    pub(super) fn show_slide(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.canvas.slides().iter().any(|slide| slide.path == path) {
            return;
        }
        self.select_frame(Some(path), cx);
        if let Some(at) = self.canvas.slide_number() {
            self.canvas_editor.slides.scroll.scroll_to_item(at);
        }
    }

    /// Makes a slide after the one on the stage.
    pub(super) fn create_slide(&mut self, cx: &mut Context<Self>) {
        let size = self.canvas.deck().map_or(deck::SIZE, |deck| deck.size);
        let first = self.canvas.slides().is_empty();
        // The app draws only drawings itself.
        let (kind, text) = if self.live.runs() {
            ("html", self.with_shared_links(&new_slide(size, first)))
        } else {
            ("svg", new_drawing(size))
        };
        let path = self.free_number(&format!("{}/Slide", self.path), kind);
        self.add_slide(path, text, Slide::default(), cx);
    }

    pub(super) fn duplicate_slide(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.canvas.slide.clone() else {
            return;
        };
        let source = match self.canvas_source(&path) {
            Ok(source) => source.to_owned(),
            Err(error) => {
                self.canvas_editor.error = Some(error);
                return cx.notify();
            }
        };
        let copy = free_name(&path, &self.frame_names());
        let slide = self
            .canvas
            .deck()
            .and_then(|deck| deck.slide(file_name(&path)));
        self.add_slide(copy, source, slide.cloned().unwrap_or_default(), cx);
    }

    fn add_slide(&mut self, path: String, text: String, like: Slide, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() || self.canvas_editor.creating {
            return;
        }
        let now = self.slides_now();
        let shown = self.canvas.slide.as_deref().map(file_name);
        let after = now
            .iter()
            .position(|slide| Some(slide.file.as_str()) == shown);
        let mut to = now.clone();
        to.insert(
            after.map_or(now.len(), |at| at + 1),
            Slide {
                file: file_name(&path).to_owned(),
                ..like
            },
        );
        let mut steps = vec![Step::Made { path: path.clone() }];
        steps.extend(self.change_slides(&now, &to, cx));
        self.write_frames(vec![(path, text)], steps, cx);
    }

    fn delete_slide(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.canvas_editor.creating {
            return;
        }
        let steps = self.remove_frames(&[path.to_owned()], cx);
        if !steps.is_empty() {
            self.canvas_editor.history.record(steps);
        }
    }

    pub(super) fn skip_slide(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut to = self.slides_now();
        for slide in &mut to {
            slide.skip ^= slide.file == file_name(path);
        }
        self.set_slides(&to, cx);
    }

    /// Gives a slide the place of the one at `to`, which makes way for it.
    pub(super) fn move_slide(&mut self, path: &str, to: usize, cx: &mut Context<Self>) {
        let mut slides = self.slides_now();
        let Some(from) = slides
            .iter()
            .position(|slide| slide.file == file_name(path))
        else {
            return;
        };
        let slide = slides.remove(from);
        slides.insert(to.min(slides.len()), slide);
        self.set_slides(&slides, cx);
        self.select_frame(Some(path.to_owned()), cx);
    }

    // ---- Notes ----

    fn write_notes(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(notes) = &mut self.fields.notes else {
            return;
        };
        let Some(of) = notes.of.clone().filter(|_| notes.text != text) else {
            return;
        };
        notes.text.clone_from(&text);
        let deck = self.canvas.detail.as_mut().and_then(|d| d.deck.as_mut());
        let Some(deck) = deck else { return };
        if let Some(problem) = &deck.problem {
            self.canvas_editor.error = Some(format!("The notes cannot be saved: {problem}"));
            return cx.notify();
        }
        let before = deck.slides.clone();
        let slide = deck
            .slides
            .iter_mut()
            .find(|slide| slide.file == file_name(&of));
        let Some(slide) = slide else { return };
        slide.notes = text;
        let list = &mut self.canvas_editor.slides;
        list.before.get_or_insert(before);
        list.typed += 1;
        let typed = list.typed;
        self.canvas_editor.epoch += 1;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTES_REST).await;
            let _ = this.update(cx, |this, cx| {
                if this.canvas_editor.slides.typed == typed {
                    this.save_slides(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// What the speaker says to the slide on the stage, under it.
    pub(super) fn render_notes(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slide = self.canvas.slide.clone()?;
        let text = self.canvas.deck()?.slide(file_name(&slide));
        let text = text.map(|slide| slide.notes.clone()).unwrap_or_default();
        let notes = self.fields.notes.as_mut()?;
        let field = notes.field.clone();
        if notes.of.as_ref() != Some(&slide) || notes.text != text {
            notes.of = Some(slide);
            notes.text.clone_from(&text);
            field.update(cx, |field, cx| field.set_value(text, window, cx));
        }
        Some(
            div()
                .flex_shrink_0()
                .w_full()
                .px_2()
                .py_1p5()
                .border_t_1()
                .border_color(rush.hair)
                .bg(rush.surface)
                .child(
                    growing_field(Textarea::new(&field), &rush)
                        .appearance(false)
                        .aria_label("Speaker notes"),
                )
                .into_any_element(),
        )
    }

    // ---- The slides in the list ----

    /// Has the slides drawn that look different from their pictures, the shown one first.
    pub(super) fn draw_slides(&mut self, cx: &mut Context<Self>) {
        let shown = self.canvas.slide.iter();
        let slides = shown.chain(self.canvas.slides().iter().map(|slide| &slide.path));
        let slides: Vec<_> = slides.cloned().collect();
        for path in slides {
            let list = &mut self.canvas_editor.slides;
            if list.drawing.len() >= PICTURES_AT_ONCE {
                return;
            }
            let Some(of) = self.live.look_of(&path) else {
                continue;
            };
            let picture = list.pictures.get(&path);
            if list.drawing.contains(&path) || picture.is_some_and(|picture| picture.of == of) {
                continue;
            }
            let again = picture.is_some();
            list.drawing.insert(path.clone());
            let epoch = self.path_epoch;
            cx.spawn(async move |this, cx| {
                if again {
                    cx.background_executor().timer(PICTURE_AGAIN).await;
                }
                let _ = this.update(cx, |this, cx| {
                    if this.path_epoch == epoch {
                        this.draw_slide(path, cx);
                    }
                });
            })
            .detach();
        }
    }

    fn draw_slide(&mut self, path: String, cx: &mut Context<Self>) {
        let width = self
            .canvas
            .placed()
            .iter()
            .find(|p| p.frame.path == path)
            .map(|p| p.size.width);
        let scale = f64::from(THUMB_WIDTH) / width.unwrap_or(deck::SIZE.width);
        let of = self.live.look_of(&path);
        let drawn = self.draw_frame(&path, LookAt::picture(scale), cx);
        let (Some(of), Some(drawn)) = (of, drawn) else {
            self.canvas_editor.slides.drawing.remove(&path);
            return;
        };
        let epoch = self.path_epoch;
        spawn_api(&self.app_state, cx, drawn, move |this, picture, cx| {
            if this.path_epoch != epoch {
                return;
            }
            let list = &mut this.canvas_editor.slides;
            list.drawing.remove(&path);
            let old = list
                .pictures
                .remove(&path)
                .and_then(|picture| picture.image);
            let new = picture
                .ok()
                .map(|seen| Arc::new(Image::from_bytes(ImageFormat::Png, seen.picture)));
            // A slide that cannot be drawn keeps the picture it had.
            if new.is_some() && new != old {
                list.replaced.extend(old.clone());
            }
            let image = new.or(old);
            list.pictures.insert(path, Picture { of, image });
            this.draw_slides(cx);
        });
    }

    /// Gives back the memory of pictures that were replaced, and of slides that are gone.
    fn drop_old_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slides: BTreeSet<_> = self
            .canvas
            .slides()
            .iter()
            .map(|slide| &slide.path)
            .collect();
        let list = &mut self.canvas_editor.slides;
        let gone: Vec<_> = list
            .pictures
            .extract_if(|path, _| !slides.contains(path))
            .filter_map(|(_, picture)| picture.image)
            .collect();
        let replaced = std::mem::take(&mut list.replaced);
        for image in replaced.into_iter().chain(gone) {
            if let Some(drawn) = image.clone().get_render_image(window, cx) {
                cx.drop_image(drawn, Some(window));
            }
            image.remove_asset(cx);
        }
    }

    fn slide_picture(&self, slide: &CanvasFrame) -> AnyElement {
        let list = &self.canvas_editor.slides;
        let running = list.pictures.get(&slide.path).and_then(|p| p.image.clone());
        // Where slides do not run the app has drawn them itself.
        let drawn = match self.canvas.images.get(&frame_key(slide)) {
            Some(FrameImage::Ready(drawing)) => Some(drawing),
            _ => self.canvas.stale_images.get(&slide.path),
        };
        let bitmap = |image: Arc<Image>| {
            img(image)
                .size_full()
                .object_fit(ObjectFit::Fill)
                .into_any_element()
        };
        match (running, drawn) {
            (Some(image), _) => bitmap(image),
            (None, Some(FrameDrawing::Bitmap(image))) => bitmap(image.clone()),
            (None, Some(FrameDrawing::Vector(scene))) => {
                vector_paint::render(scene.clone()).into_any_element()
            }
            (None, None) => div().into_any_element(),
        }
    }

    pub(super) fn render_slide_list(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.drop_old_pictures(window, cx);
        let bots = self.bots_on_slides(cx);
        let shown = self.canvas.slide.clone();
        let placed = self.canvas.placed();
        let rows: Vec<_> = placed
            .iter()
            .enumerate()
            .map(|(ix, placed)| {
                let slide = &placed.frame;
                let path = slide.path.clone();
                let skip = self
                    .canvas
                    .deck()
                    .and_then(|deck| deck.slide(file_name(&path)))
                    .is_some_and(|slide| slide.skip);
                let on = shown.as_ref() == Some(&path);
                let ratio = placed.size.height / placed.size.width.max(1.0);
                let height = (THUMB_WIDTH * ratio as f32).clamp(24.0, THUMB_WIDTH * 2.0);
                let dragged = Dragged {
                    path: path.clone(),
                    from: ix,
                    image: self
                        .canvas_editor
                        .slides
                        .pictures
                        .get(&path)
                        .and_then(|picture| picture.image.clone()),
                    height,
                };
                let picture = div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(THUMB_WIDTH))
                    .h(px(height))
                    .overflow_hidden()
                    .bg(white())
                    .child(self.slide_picture(slide))
                    // Over the picture, which would cover a border of its own.
                    .child(div().absolute().inset_0().map(|ring| match on {
                        true => ring.border_2().border_color(rush.accent),
                        false => ring.border_1().border_color(rush.border),
                    }))
                    .child(h_flex().absolute().right_1().bottom_1().gap_0p5().children(
                        bots.get(&path).into_iter().flatten().map(|bot| {
                            let state = self.app_state.read(cx);
                            let known = state.agents.iter().find(|agent| agent.id == *bot);
                            render_bot_avatar(known, bot, 18.0, cx)
                        }),
                    ));
                let menu = cx.entity().downgrade();
                let on_menu = path.clone();
                h_flex()
                    .id(piece_id("deck-slide", ix))
                    .role(gpui::Role::ListItem)
                    .aria_label(SharedString::from(format!(
                        "Slide {}, {}",
                        ix + 1,
                        slide.name
                    )))
                    .items_start()
                    .py_1()
                    .cursor_pointer()
                    .child(
                        v_flex()
                            .w(px(NUMBER_WIDTH))
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .pt_0p5()
                            .type_size(TYPE_MICRO)
                            .text_color(if on {
                                rush.accent_text
                            } else {
                                rush.text_subtle
                            })
                            .child((ix + 1).to_string())
                            .when(skip, |column| {
                                column.child(
                                    Icon::new(IconName::EyeOff)
                                        .size(ICON_SM)
                                        .text_color(rush.icon),
                                )
                            }),
                    )
                    .child(picture.when(skip, |picture| picture.opacity(0.45)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
                    )
                    .on_click(cx.listener({
                        let path = path.clone();
                        move |this, _, _, cx| this.select_frame(Some(path.clone()), cx)
                    }))
                    .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .drag_over::<Dragged>(move |style, dragged, _, _| {
                        // The line is where the slide goes: after this one when it comes from
                        // before it. It takes its room from the padding.
                        let style = style.border_color(rush.accent);
                        match dragged.from.cmp(&ix) {
                            Ordering::Less => style.border_b_2().pb(px(2.0)),
                            Ordering::Equal => style,
                            Ordering::Greater => style.border_t_2().pt(px(2.0)),
                        }
                    })
                    .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
                        this.move_slide(&dragged.path, ix, cx);
                    }))
                    .context_menu(move |popup, _, cx| {
                        let _ = menu.update(cx, |this, cx| {
                            this.select_frame(Some(on_menu.clone()), cx);
                        });
                        slide_menu(popup, &menu, &on_menu, skip)
                    })
            })
            .collect();
        v_flex()
            .id("deck-slides")
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .px_2()
            .py_1()
            .overflow_y_scroll()
            .track_scroll(&self.canvas_editor.slides.scroll)
            .border_r_1()
            .border_color(rush.hair)
            .bg(rush.surface)
            .children(rows)
            .into_any_element()
    }

    /// The bots at work on each slide.
    fn bots_on_slides(&self, cx: &gpui::App) -> HashMap<String, Vec<String>> {
        let placed = self.canvas.placed();
        let mut bots: HashMap<String, Vec<String>> = HashMap::new();
        for cursor in self.shown_cursors(cx) {
            if let Some(at) = self.frame_of_cursor(&cursor, &placed) {
                bots.entry(at.frame.path.clone())
                    .or_default()
                    .push(cursor.bot_id.clone());
            }
        }
        bots
    }
}

fn slide_menu(menu: Menu, page: &gpui::WeakEntity<FilePage>, path: &str, skipped: bool) -> Menu {
    let item = |label: &'static str, act: fn(&mut FilePage, &str, &mut Context<FilePage>)| {
        let (page, path) = (page.clone(), path.to_owned());
        MenuItem::new(label).on_click(move |_, _, cx| {
            let _ = page.update(cx, |this, cx| act(this, &path, cx));
        })
    };
    let skip = if skipped {
        "Show When Presenting"
    } else {
        "Skip When Presenting"
    };
    menu.item(item("New Slide", |this, _, cx| this.create_slide(cx)))
        .item(item("Duplicate", |this, _, cx| this.duplicate_slide(cx)).keys("⌘D"))
        .item(item(skip, |this, path, cx| this.skip_slide(path, cx)))
        .separator()
        .item(
            item("Delete", |this, path, cx| this.delete_slide(path, cx))
                .keys("⌫")
                .destructive(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::canvas::{FrameKind, parse_frame};

    #[test]
    fn a_new_slide_is_as_large_as_the_deck_says_and_has_text_to_change() {
        let size = FrameSize {
            width: 1080.0,
            height: 1350.0,
        };
        for first in [true, false] {
            let slide = new_slide(size, first);
            assert!(!slide.contains('%'), "{slide}");
            assert!(slide.contains("width: 1080px; height: 1350px"));
            let layers = parse_frame(&slide, FrameKind::Html).layers;
            let tags: Vec<_> = layers.iter().map(|layer| layer.tag.as_str()).collect();
            assert_eq!(tags, ["h1", "p"]);
        }
        assert_eq!(parse_frame(&new_drawing(size), FrameKind::Svg).size, size);
    }

    #[test]
    fn what_a_canvas_says_of_a_frame_is_said_of_a_slide() {
        assert_eq!(
            of_slides("This frame is no longer in the canvas."),
            "This slide is no longer in the deck."
        );
        assert_eq!(
            of_slides("The frames keep stopping."),
            "The slides keep stopping."
        );
    }
}
