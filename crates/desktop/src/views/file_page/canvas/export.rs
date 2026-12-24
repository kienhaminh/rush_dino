//! What a canvas and a deck are exported as: all of it as a PDF or a PowerPoint file, and the
//! picked frame or the slide on the stage as a picture or the drawing it is.
use futures::{FutureExt as _, StreamExt as _, TryStreamExt as _};
use gpui::{App, Context, Window};

use super::FilePage;
use crate::models::canvas::{FrameKind, FrameSize};
use crate::models::export::page;
use crate::models::export::pptx::{self, Slide};
use crate::models::spaces::{FileKind, file_name, file_stem};
use crate::views::file_page::export::{Export, Exported, Format, Written, off_thread, without};
use crate::web_page::{self, LookAt, Seen, Take};

/// Frames drawn at once.
const FRAMES_AT_ONCE: usize = 3;
/// How much larger than the frame a picture of it is.
const SHARP: f64 = 2.0;

/// A look for an export. The frame says how large it is.
fn look(take: Take, scale: f64) -> LookAt {
    LookAt {
        take,
        scale,
        ..LookAt::window(1, 1, 0)
    }
}

impl FilePage {
    pub(in super::super) fn canvas_formats(&self) -> Vec<(Format, &'static str)> {
        let slides = self.kind == FileKind::Slides;
        let runs = self.live.runs();
        let mut formats = Vec::new();
        if runs && !self.frames_out().is_empty() {
            if slides {
                formats.push((Format::PowerPoint, "PowerPoint (.pptx)"));
                formats.push((Format::Pdf, "PDF (.pdf)"));
            } else {
                formats.push((Format::Pdf, "All frames as PDF (.pdf)"));
            }
        }
        let Some((_, kind)) = self.frame_out() else {
            return formats;
        };
        if runs {
            let label = if slides {
                "This slide as a picture (.png)"
            } else {
                "This frame as a picture (.png)"
            };
            formats.push((Format::Picture, label));
        }
        if kind == FrameKind::Svg {
            formats.push((Format::Drawing, "This drawing (.svg)"));
        }
        formats
    }

    /// The frames that are exported together, each with its place among all.
    fn frames_out(&self) -> Vec<(usize, String)> {
        if self.kind == FileKind::Slides {
            return self.slides_shown();
        }
        let frames = self.canvas.placed().into_iter().enumerate();
        frames.map(|(ix, placed)| (ix, placed.frame.path)).collect()
    }

    /// The one frame that is picked, or the slide on the stage.
    fn frame_out(&self) -> Option<(String, FrameKind)> {
        let picked = self.canvas.picked_frames();
        let frame = match picked.as_slice() {
            [one] => one.frame.clone(),
            _ => {
                let slide = self.canvas.slide.as_ref()?;
                let mut slides = self.canvas.slides().iter();
                slides.find(|frame| &frame.path == slide)?.clone()
            }
        };
        Some((frame.path, frame.kind))
    }

    pub(in super::super) fn export_canvas(
        &mut self,
        format: Format,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<Export, String> {
        const WAIT: &str = "Wait until all frames are read, then export again.";
        // A look is as sharp as the screen it is taken on.
        let sharp = SHARP / f64::from(window.scale_factor());
        let stem = file_stem(&self.path);
        let frame = self.frame_out();
        Ok(match (format, frame) {
            (Format::PowerPoint, _) => Export {
                name: format!("{stem}.pptx"),
                written: self.write_presentation(sharp, cx).ok_or(WAIT)?.boxed(),
            },
            (Format::Picture, Some((path, _))) => {
                let drawn = self.draw_frame(&path, look(Take::Picture, sharp), cx);
                let drawn = drawn.ok_or(WAIT)?;
                Export {
                    name: format!("{}.png", file_stem(&path)),
                    written: async move { drawn.await.map(|seen| seen.picture.into()) }.boxed(),
                }
            }
            (Format::Drawing, Some((path, _))) => Export {
                name: format!("{}.svg", file_stem(&path)),
                written: self.write_drawing(path, cx)?.boxed(),
            },
            _ => {
                let drawn = self.draw_pdf(cx).ok_or(WAIT)?;
                Export {
                    name: format!("{stem}.pdf"),
                    written: async move { drawn.await.map(Exported::from) }.boxed(),
                }
            }
        })
    }

    /// Looks at all frames that are exported together, once they are read.
    fn look_at_all(
        &self,
        at: LookAt,
        cx: &App,
    ) -> Option<impl Future<Output = Result<Vec<Seen>, String>> + Send + use<>> {
        let word = match self.kind {
            FileKind::Slides => "Slide",
            _ => "Frame",
        };
        let mut looks = Vec::new();
        for (ix, path) in self.frames_out() {
            let look = self.draw_frame(&path, at, cx)?;
            looks.push(async move {
                let seen = look.await;
                seen.map_err(|error| format!("{word} {}: {error}", ix + 1))
            });
        }
        let looks = futures::stream::iter(looks).buffered(FRAMES_AT_ONCE);
        Some(looks.try_collect())
    }

    /// Draws all frames as a PDF with a page for each.
    pub(in super::super) fn draw_pdf(
        &self,
        cx: &App,
    ) -> Option<impl Future<Output = Result<Vec<u8>, String>> + Send + use<>> {
        let pages = self.look_at_all(look(Take::Sheet, 1.0), cx)?;
        Some(async move {
            let pages = pages.await?.into_iter().map(|seen| seen.picture);
            web_page::bind(pages.collect())
        })
    }

    fn write_presentation(
        &self,
        sharp: f64,
        cx: &App,
    ) -> Option<impl Future<Output = Written> + Send + use<>> {
        let looks = self.look_at_all(look(Take::Words, sharp), cx)?;
        let deck = self.canvas.deck()?;
        let size = deck.size;
        let placed = self.canvas.placed();
        let slides: Vec<(FrameSize, String)> = self
            .frames_out()
            .iter()
            .map(|(_, path)| {
                let own = placed.iter().find(|placed| &placed.frame.path == path);
                let notes = deck.slide(file_name(path)).map(|slide| slide.notes.clone());
                (
                    own.map_or(size, |placed| placed.size),
                    notes.unwrap_or_default(),
                )
            })
            .collect();
        Some(async move {
            let seen = looks.await?;
            off_thread(move || {
                let slides = seen.into_iter().zip(slides).map(|(seen, (size, notes))| {
                    let words = seen.words.ok_or("the words of a slide could not be read")?;
                    Ok(Slide {
                        size,
                        picture: seen.picture,
                        words: serde_json::from_str(&words).map_err(|error| error.to_string())?,
                        notes,
                    })
                });
                let slides = slides.collect::<Result<Vec<_>, String>>()?;
                pptx::presentation(size, &slides).map(Exported::from)
            })
            .await
        })
    }

    /// The drawing with the pictures and styles it names in it.
    fn write_drawing(
        &self,
        path: String,
        cx: &App,
    ) -> Result<impl Future<Output = Written> + use<>, String> {
        let text = self
            .live
            .text_of(&path)
            .ok_or("The drawing is not read yet.")?;
        let text = text.to_owned();
        let api = self.api(cx).ok_or("RushDino is not connected.")?;
        let files = api.canvas_files(&self.space_id).map_err(|e| e.message)?;
        Ok(off_thread(move || {
            let alone = page::drawing(&path, &text, &|path| files.read(path))?;
            Ok(Exported {
                bytes: alone.text.into_bytes(),
                note: without(&alone.missing),
            })
        }))
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use gpui::TestAppContext;
    use serde_json::json;

    use super::super::live_tests::Canvas;

    const LOGIN: &str = "<body><h1>Hello</h1></body>\n";
    const CARD: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\">\
        <style>@import \"look.css\";</style><image href=\"dot.svg\"/></svg>\n";

    fn labels(canvas: &Canvas, cx: &gpui::VisualTestContext) -> Vec<&'static str> {
        canvas.page.read_with(cx, |page, _| {
            let formats = page.canvas_formats();
            formats.into_iter().map(|(_, label)| label).collect()
        })
    }

    #[gpui::test]
    fn the_picked_frame_says_what_it_can_be(cx: &mut TestAppContext) {
        let files = [
            ("Home/Login.html", LOGIN),
            ("Home/Card.svg", CARD),
            ("Home/look.css", "rect { fill: teal }"),
        ];
        let (canvas, cx) = Canvas::open_file(cx, "Export.canvas", &files, 2);
        let all = "All frames as PDF (.pdf)";
        let picture = "This frame as a picture (.png)";
        assert_eq!(labels(&canvas, cx), [all]);
        let pick = |cx: &mut gpui::VisualTestContext, frames: &[&str]| {
            let frames: Vec<_> = frames.iter().map(|frame| canvas.path(frame)).collect();
            canvas.says(
                cx,
                json!({ "said": "select", "frames": frames, "path": null, "info": null }),
            );
        };
        pick(cx, &["Home/Login.html"]);
        assert_eq!(labels(&canvas, cx), [all, picture]);
        pick(cx, &["Home/Card.svg"]);
        assert_eq!(labels(&canvas, cx), [all, picture, "This drawing (.svg)"]);

        let drawing = canvas.page.read_with(cx, |page, cx| {
            page.write_drawing(canvas.path("Home/Card.svg"), cx)
                .unwrap()
        });
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let drawing = runtime.block_on(drawing).unwrap();
        let text = String::from_utf8(drawing.bytes).unwrap();
        assert!(text.starts_with("<svg xmlns="), "{text}");
        assert!(text.contains("@import url(\"data:text/css"), "{text}");
        let note = "Exported without dot.svg, which could not be read.";
        assert_eq!(drawing.note.as_deref(), Some(note));

        pick(cx, &["Home/Login.html", "Home/Card.svg"]);
        assert_eq!(labels(&canvas, cx), [all], "one picture shows one frame");
    }

    #[gpui::test]
    fn a_deck_leaves_without_its_skipped_slides(cx: &mut TestAppContext) {
        let list = r#"{"slides": [{"file": "A.html", "skip": true}, {"file": "B.html"}]}"#;
        let files = [("A.html", LOGIN), ("B.html", LOGIN), ("slides.json", list)];
        let (deck, cx) = Canvas::open_file(cx, "Export.slides", &files, 2);
        assert_eq!(
            labels(&deck, cx),
            [
                "PowerPoint (.pptx)",
                "PDF (.pdf)",
                "This slide as a picture (.png)"
            ]
        );
        deck.page.read_with(cx, |page, _| {
            assert_eq!(page.frames_out(), [(1, deck.path("B.html"))]);
        });
    }
}
