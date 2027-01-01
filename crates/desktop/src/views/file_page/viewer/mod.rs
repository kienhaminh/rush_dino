//! Viewers for the files RushDino shows but doesn't edit: pictures, sounds, video files and
//! PDFs, each filling the page as a stage with one floating row of tools over it, and Office
//! files, whose pages run in a web view and whose earlier versions can be looked at.

mod footage;
mod framing;
mod inline;
pub(crate) use inline::InlineMedia;
mod office;
mod pages;
mod picture;
mod sound;
mod versions;

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::SystemTime};

use gpui::{
    AnyElement, App, Bounds, Context, IntoElement as _, Keystroke, ParentElement as _, Pixels,
    RenderImage, Styled as _, SvgRenderer, Window, div,
};
use gpui_component::Disableable as _;
use gpui_kit_assets::IconName as KitIcon;

use super::{FileKind, FilePage};
use crate::models::media;
use crate::shell::WINDOW_HEADER_HEIGHT;
use crate::theme::{
    RushTheme, action_icon, dock_gap, dock_number, loading_line, notice, secondary_button,
    stage_glow, stage_light,
};

/// The file on disk as it was last read: a poll reads it again only once this changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    file: PathBuf,
    bytes: u64,
    changed: Option<SystemTime>,
}

#[derive(Default)]
enum Shown {
    #[default]
    Nothing,
    Picture(picture::PictureView),
    Sound(sound::SoundView),
    Footage(footage::FootageView),
    Pages(pages::PagesView),
    Office(office::OfficeView),
}

/// What a background read brings back.
enum Read {
    Picture(media::picture::Picture),
    Sound(media::sound::Sound),
    Footage(footage::Reel),
    Pages(media::pdf::Document),
    Office(media::office::Office),
}

#[derive(Default)]
pub(super) struct ViewerState {
    shown: Shown,
    version: Option<Version>,
    reading: bool,
    error: Option<String>,
    versions: versions::Versions,
    /// Where the stage was last drawn, to tell what is under the pointer.
    stage: Rc<Cell<Bounds<Pixels>>>,
    /// Pictures no longer shown, still held by the graphics memory.
    spent: Vec<Arc<RenderImage>>,
    /// A file a capture shows without a server.
    #[cfg(feature = "visual-snapshot")]
    pub(super) fixture: Option<PathBuf>,
}

impl ViewerState {
    /// The file has another path: what was read under the old one is asked for again.
    pub(super) fn reset_for_retarget(&mut self) {
        self.versions = Default::default();
    }

    /// Stops what plays; the place in the file stays.
    pub(super) fn pause(&mut self) {
        match &mut self.shown {
            Shown::Sound(sound) => sound.pause(),
            Shown::Footage(footage) => footage.player.pause(),
            _ => {}
        }
    }

    /// What the file is, in a few words for the header.
    pub(super) fn facts(&self) -> Vec<String> {
        match &self.shown {
            Shown::Nothing => Vec::new(),
            Shown::Picture(view) => view.facts(),
            Shown::Sound(view) => view.facts(),
            Shown::Footage(view) => view.facts(),
            Shown::Pages(view) => view.facts(),
            Shown::Office(view) => view.facts(),
        }
    }

    /// Lets go of the pictures the page no longer shows.
    fn free(&mut self, cx: &mut App) {
        for image in self.spent.drain(..) {
            cx.drop_image(image, None);
        }
    }

    /// The page is closing: every picture goes from the graphics memory.
    pub(super) fn close(&mut self, cx: &mut App) {
        self.retire();
        self.free(cx);
    }

    /// Puts what is shown aside, for something newer.
    fn retire(&mut self) {
        match std::mem::take(&mut self.shown) {
            Shown::Nothing | Shown::Office(_) => {}
            Shown::Picture(view) => self.spent.extend(view.images()),
            Shown::Sound(view) => self.spent.extend(view.images()),
            Shown::Footage(view) => self.spent.extend(view.images()),
            Shown::Pages(view) => self.spent.extend(view.images()),
        }
    }
}

/// Reads `file` when it is not the `seen` version any more. Decodes, so never on the UI thread.
fn read_newer(
    file: PathBuf,
    kind: FileKind,
    seen: Option<Version>,
    svg: SvgRenderer,
) -> Option<(Option<Version>, Result<Read, String>)> {
    let now = match std::fs::metadata(&file) {
        Ok(data) => Version {
            file: file.clone(),
            bytes: data.len(),
            changed: data.modified().ok(),
        },
        // A file that went away keeps its picture on screen; one never seen says so.
        Err(_) if seen.is_some() => return None,
        Err(_) => return Some((None, Err("This file is no longer in the Space.".into()))),
    };
    if seen.as_ref() == Some(&now) {
        return None;
    }
    let read = match kind {
        FileKind::Image => media::picture::read(&file, &svg).map(Read::Picture),
        FileKind::Audio => media::sound::read(&file).map(Read::Sound),
        FileKind::Footage => footage::read(&file, now.bytes).map(Read::Footage),
        FileKind::Pdf => media::pdf::read(&file).map(Read::Pages),
        FileKind::Office => media::office::read(&file, now.bytes).map(Read::Office),
        _ => Err("RushDino can't show this file.".into()),
    };
    Some((Some(now), read))
}

impl FilePage {
    /// Shows the file, and shows it again when it changes on disk (a bot drew a new version).
    pub(super) fn load_viewer(&mut self, cx: &mut Context<Self>) {
        if self.viewer.reading {
            return;
        }
        let file = match self.viewed_file(cx) {
            Some(Ok(file)) => file,
            Some(Err(reason)) => {
                if matches!(self.viewer.shown, Shown::Nothing) {
                    self.viewer.error = Some(reason);
                }
                return;
            }
            None => return,
        };
        self.viewer.reading = true;
        let (kind, seen, svg) = (self.kind, self.viewer.version.clone(), cx.svg_renderer());
        let read = cx
            .background_executor()
            .spawn(async move { read_newer(file, kind, seen, svg) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.viewer.reading = false;
                if let Some((version, read)) = read {
                    this.show_read(version, read, cx);
                }
            });
        })
        .detach();
    }

    /// The file on this computer, or why it can't be reached. `None` before the server answers.
    fn viewed_file(&self, cx: &App) -> Option<Result<PathBuf, String>> {
        #[cfg(feature = "visual-snapshot")]
        if let Some(file) = &self.viewer.fixture {
            return Some(Ok(file.clone()));
        }
        if let Some(earlier) = self.viewer.versions.earlier_file() {
            return Some(Ok(earlier.clone()));
        }
        Some(
            self.api(cx)?
                .local_space_path(&self.space_id, &self.path)
                .map_err(|err| err.message),
        )
    }

    fn show_read(
        &mut self,
        version: Option<Version>,
        read: Result<Read, String>,
        cx: &mut Context<Self>,
    ) {
        self.viewer.version = version;
        self.load_office_versions(cx);
        match read {
            Err(error) => {
                // Half-written by a bot, perhaps: what was there stays until it reads again.
                if matches!(self.viewer.shown, Shown::Nothing) {
                    self.viewer.error = Some(error);
                }
            }
            Ok(read) => {
                self.viewer.error = None;
                let read = match (&mut self.viewer.shown, read) {
                    // The same view goes on with the newer file, where the user is in it.
                    (Shown::Office(view), Read::Office(office)) => {
                        view.changed(office);
                        return cx.notify();
                    }
                    (_, read) => read,
                };
                let framing = match &self.viewer.shown {
                    Shown::Picture(view) => view.framing,
                    _ => Default::default(),
                };
                self.viewer.retire();
                self.viewer.shown = match read {
                    Read::Picture(picture) => {
                        Shown::Picture(picture::PictureView::new(picture, framing))
                    }
                    Read::Sound(sound) => Shown::Sound(sound::SoundView::new(sound)),
                    Read::Footage(reel) => Shown::Footage(footage::FootageView::new(reel)),
                    Read::Pages(document) => Shown::Pages(pages::PagesView::new(document)),
                    Read::Office(office) => {
                        // Quitting drops no page, and this one's copy of the file is on disk.
                        let quit = cx.on_app_quit(|this, _| {
                            this.viewer.shown = Shown::Nothing;
                            async {}
                        });
                        Shown::Office(office::OfficeView::new(office, quit))
                    }
                };
                self.viewer.free(cx);
                if matches!(self.viewer.shown, Shown::Footage(_)) {
                    self.load_filmstrip(cx);
                    self.tick_viewer(cx);
                }
            }
        }
        cx.notify();
    }

    /// The light of what the page shows, behind its header and its stage alike.
    pub(super) fn render_backdrop(&self, rush: RushTheme) -> Option<AnyElement> {
        let light = match &self.viewer.shown {
            Shown::Picture(view) => Some(view.light()),
            Shown::Sound(view) => match view.light() {
                Some(cover) => Some(cover),
                None => return Some(stage_glow(&rush).into_any_element()),
            },
            Shown::Footage(view) => view.player.light(),
            _ => None,
        };
        light.map(|light| stage_light(light).into_any_element())
    }

    pub(super) fn render_viewer(
        &mut self,
        rush: RushTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let height = f32::from(window.viewport_size().height - WINDOW_HEADER_HEIGHT);
        let stage = self.viewer.stage.clone();
        let probe = gpui::canvas(move |bounds, _, _| stage.set(bounds), |_, _, _, _| {})
            .absolute()
            .size_full();
        let content = match &self.viewer.shown {
            Shown::Nothing => self.render_unread(rush, cx),
            Shown::Picture(view) => self.render_picture(view, (width, height), rush, cx),
            Shown::Sound(view) => self.render_sound(view, (width, height), rush, cx),
            Shown::Footage(view) => self.render_footage(view, (width, height), rush, cx),
            Shown::Pages(_) => self.render_pages((width, height), rush, window, cx),
            Shown::Office(_) => self.render_office(rush, window, cx),
        };
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(probe)
            .child(content)
            .into_any_element()
    }

    /// Before the file is read, or when it can't be: what went wrong and the way to it anyway.
    fn render_unread(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let page = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_6();
        match &self.viewer.error {
            Some(error) => page.child(notice(
                "This file can't be shown here",
                error.clone(),
                Some(
                    secondary_button("viewer-open-elsewhere")
                        .label("Open in Default App")
                        .on_click(cx.listener(|this, _, _, cx| this.open_elsewhere(cx)))
                        .into_any_element(),
                ),
                &rush,
            )),
            None => page.child(loading_line("Opening…", &rush)),
        }
        .into_any_element()
    }

    /// Keys while the page itself has the focus.
    pub(super) fn viewer_key(
        &mut self,
        keys: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken = match (&self.viewer.shown, keys.modifiers.platform) {
            (Shown::Nothing, _) => false,
            (Shown::Picture(_) | Shown::Pages(_) | Shown::Office(_), true) => {
                match keys.key.as_str() {
                    "=" | "+" => self.zoom_view(Zoom::In, cx),
                    "-" => self.zoom_view(Zoom::Out, cx),
                    "0" => self.zoom_view(Zoom::Fit, cx),
                    _ => false,
                }
            }
            (_, true) => false,
            (Shown::Picture(_), false) => match keys.key.as_str() {
                "left" => self.show_neighbour(-1, window, cx),
                "right" => self.show_neighbour(1, window, cx),
                _ => false,
            },
            (Shown::Pages(_), false) => self.page_view_key(keys, cx),
            (Shown::Office(view), false) => view.key(keys),
            (Shown::Sound(_), false) => match keys.key.as_str() {
                "space" => self.toggle_sound(cx),
                "left" => self.skip_sound(-sound::SKIP, cx),
                "right" => self.skip_sound(sound::SKIP, cx),
                _ => false,
            },
            (Shown::Footage(_), false) => self.footage_key(keys, cx),
        };
        if taken {
            cx.stop_propagation();
        }
    }

    fn zoom_view(&mut self, zoom: Zoom, cx: &mut Context<Self>) -> bool {
        match &mut self.viewer.shown {
            Shown::Picture(_) => self.zoom_picture(zoom, cx),
            Shown::Pages(_) => self.zoom_pages(zoom, cx),
            Shown::Office(view) => view.zoom(zoom),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Follows what plays, about thirty times a second, until it stops.
    fn tick_viewer(&mut self, cx: &mut Context<Self>) {
        let ticking = match &mut self.viewer.shown {
            Shown::Footage(view) => &mut view.ticking,
            Shown::Sound(view) => &mut view.ticking,
            _ => return,
        };
        if std::mem::replace(ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(33))
                    .await;
                let more = this.update(cx, |this, cx| {
                    let more = match &mut this.viewer.shown {
                        Shown::Footage(view) => view.tick(cx),
                        Shown::Sound(view) => view.tick(),
                        _ => false,
                    };
                    cx.notify();
                    more
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}

/// A step of the zoom tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zoom {
    In,
    Out,
    /// All of it at once.
    Fit,
}

/// The stops of a zoom whose 1 is the page fitted to the window.
const ZOOMS: [f32; 9] = [0.5, 0.67, 0.8, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0];

fn next_zoom(now: f32, zoom: Zoom) -> Option<f32> {
    match zoom {
        Zoom::In => ZOOMS.iter().copied().find(|stop| *stop > now + 0.01),
        Zoom::Out => ZOOMS.iter().rev().copied().find(|stop| *stop < now - 0.01),
        Zoom::Fit => Some(1.0),
    }
}

/// Whether `zoom` is the smallest and the largest there is.
fn zoom_limits(zoom: f32) -> (bool, bool) {
    (zoom <= ZOOMS[0], zoom >= ZOOMS[ZOOMS.len() - 1])
}

/// The tools of a dock that go through pages: back, which one is read, on. None for one page.
fn page_tools(
    (at, count): (usize, usize),
    (back, on): (&'static str, &'static str),
    rush: &RushTheme,
    cx: &mut Context<FilePage>,
) -> Vec<AnyElement> {
    if count < 2 {
        return Vec::new();
    }
    let go = |to: usize| {
        cx.listener(move |this: &mut FilePage, _: &gpui::ClickEvent, _, cx| {
            match &this.viewer.shown {
                Shown::Pages(view) => view.go_to(to),
                Shown::Office(view) => view.go_to(to),
                _ => {}
            }
            cx.notify();
        })
    };
    let (before, after) = (go(at.saturating_sub(1)), go(at + 1));
    vec![
        action_icon("viewer-previous", KitIcon::ChevronUp, back)
            .disabled(at == 0)
            .on_click(before)
            .into_any_element(),
        dock_number(format!("{} / {count}", at + 1), 44.0, rush),
        action_icon("viewer-next", KitIcon::ChevronDown, on)
            .disabled(at + 1 >= count)
            .on_click(after)
            .into_any_element(),
        dock_gap(rush).into_any_element(),
    ]
}

/// The zoom tools of a dock: smaller, the scale now, larger, and all of it.
fn zoom_tools(
    percent: f32,
    (smallest, largest): (bool, bool),
    fitted: bool,
    rush: &RushTheme,
    cx: &mut Context<FilePage>,
) -> Vec<AnyElement> {
    let zoom = |zoom: Zoom| {
        cx.listener(move |this: &mut FilePage, _: &gpui::ClickEvent, _, cx| {
            this.zoom_view(zoom, cx);
        })
    };
    let (out, larger, fit) = (zoom(Zoom::Out), zoom(Zoom::In), zoom(Zoom::Fit));
    vec![
        action_icon("viewer-zoom-out", KitIcon::Minus, "Zoom out")
            .disabled(smallest)
            .on_click(out)
            .into_any_element(),
        dock_number(format!("{:.0}%", percent * 100.0), 44.0, rush),
        action_icon("viewer-zoom-in", KitIcon::Plus, "Zoom in")
            .disabled(largest)
            .on_click(larger)
            .into_any_element(),
        action_icon("viewer-fit", KitIcon::Scan, "Fit")
            .toggled(fitted)
            .on_click(fit)
            .into_any_element(),
    ]
}

/// A moment as a player shows it: "0:07", "12:30", "1:02:03".
fn moment(seconds: f64) -> String {
    let all = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moment_formats_seconds_as_player_timestamp_and_clamps_negative() {
        assert_eq!(moment(7.9), "0:07");
        assert_eq!(moment(750.0), "12:30");
        assert_eq!(moment(3_723.0), "1:02:03");
        assert_eq!(moment(-1.0), "0:00");
    }

    // Failure cases: every poll decodes the file again, a new version never shows, or a file
    // that is briefly gone (replaced by a bot) blanks the page.
    #[test]
    fn read_newer_skips_unchanged_reloads_on_change_and_ignores_transient_removal() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        let svg = || SvgRenderer::new(Arc::new(()));
        let save = |side| image::RgbaImage::new(side, side).save(&file).unwrap();
        save(4);
        let read = |seen| read_newer(file.clone(), FileKind::Image, seen, svg());
        let (seen, first) = read(None).unwrap();
        assert!(first.is_ok());
        assert!(read(seen.clone()).is_none());
        save(300);
        let (newer, second) = read(seen).unwrap();
        assert!(matches!(second, Ok(Read::Picture(p)) if p.width == 300));
        std::fs::remove_file(&file).unwrap();
        assert!(read(newer).is_none());
        assert!(read(None).unwrap().1.is_err());
    }
}
