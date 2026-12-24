//! What leaves the Space from a canvas: a frame as a picture, a deck as a PDF.
use futures::{StreamExt as _, TryStreamExt as _};
use gpui::{Context, Window};

use super::{FilePage, spawn_api};
use crate::models::spaces::file_stem;
use crate::web_page::{self, LookAt, Take};

/// Slides drawn at once.
const PAGES_AT_ONCE: usize = 3;

impl FilePage {
    /// Whether the slides of a deck can be saved as something else now.
    pub(in super::super) fn exports_slides(&self) -> bool {
        self.live.runs() && !self.canvas_editor.exporting && !self.slides_shown().is_empty()
    }

    /// Saves what the picked frame shows, or the slide on the stage, as a picture twice as large.
    pub(in super::super) fn export_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        let picked = self.canvas.selected_frame.as_ref();
        let Some(path) = picked.or(self.canvas.slide.as_ref()).cloned() else {
            return;
        };
        // A look is as sharp as the screen it is taken on.
        let at = LookAt {
            scale: 2.0 / f64::from(window.scale_factor()),
            ..LookAt::window(1, 1, 0)
        };
        if let Some(drawn) = self.draw_frame(&path, at, cx) {
            self.save_drawn(format!("{}.png", file_stem(&path)), drawn, cx);
        }
    }

    /// Saves the slides that are shown as a PDF with a page for each.
    pub(in super::super) fn export_deck(&mut self, cx: &mut Context<Self>) {
        match self.draw_deck(cx) {
            Some(drawn) => {
                self.save_drawn(format!("{}.pdf", file_stem(&self.path)), drawn, cx);
            }
            None => {
                self.canvas_editor.error = Some("Wait until all slides are read.".to_owned());
                cx.notify();
            }
        }
    }

    /// Draws the deck as a PDF, once all of it is read.
    pub(in super::super) fn draw_deck(
        &self,
        cx: &gpui::App,
    ) -> Option<impl Future<Output = Result<Vec<u8>, String>> + Send + use<>> {
        let at = LookAt {
            take: Take::Sheet,
            ..LookAt::window(1, 1, 0)
        };
        let mut pages = Vec::new();
        for (ix, path) in self.slides_shown() {
            let page = self.draw_frame(&path, at, cx)?;
            pages.push(async move {
                let page = page.await;
                page.map_err(|error| format!("Slide {}: {error}", ix + 1))
            });
        }
        Some(async move {
            let pages = futures::stream::iter(pages).buffered(PAGES_AT_ONCE);
            web_page::bind(pages.try_collect().await?)
        })
    }

    /// Asks where to save what is being drawn meanwhile.
    fn save_drawn(
        &mut self,
        name: String,
        drawn: impl Future<Output = Result<Vec<u8>, String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.canvas_editor.exporting, true) {
            return;
        }
        let folder = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let choice = cx.prompt_for_new_path(&folder, Some(&name));
        let (send, picture) = futures::channel::oneshot::channel();
        spawn_api(&self.app_state, cx, drawn, move |_, picture, _| {
            let _ = send.send(picture);
        });
        cx.spawn(async move |this, cx| {
            let saved = async {
                let Ok(Ok(Some(file))) = choice.await else {
                    return Ok(());
                };
                let picture = picture
                    .await
                    .map_err(|_| "The app is closing.".to_owned())??;
                cx.background_executor()
                    .spawn(async move { std::fs::write(file, picture) })
                    .await
                    .map_err(|error| error.to_string())
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.canvas_editor.exporting = false;
                if let Err(error) = saved {
                    this.canvas_editor.error = Some(format!("Could not export {name}: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
