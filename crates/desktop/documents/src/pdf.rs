//! A PDF's letters, page by page, put back into lines in the order people read them.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    time::{Duration, Instant},
};

use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
    font::{Glyph, GlyphRun},
    hayro_cmap::{BfString, WritingMode},
    hayro_syntax::{DecryptionError, LoadPdfError, Pdf, page::Page},
    interpret_page,
    kurbo::{BezPath, Point, Rect, Shape},
};

use crate::{INVALID, LOCKED, Problem, Written};

mod layout;

use layout::{Letter, Rule};

/// How long the pages of one file may take. What is left of a file past it says so.
const PATIENCE: Duration = Duration::from_secs(40);
/// Lines of a page that are looked at; past this it is a drawing, and tells nothing of tables.
const MAX_RULES: usize = 4_000;
/// Letters of one page that are read.
const MAX_LETTERS: usize = 200_000;
/// A page where this share of the letters has no meaning cannot be read as text.
const UNKNOWN: f32 = 0.3;

/// The pages' text in `out`, each under its number. Gives how many pages there are, and how many
/// of those read have text.
pub(crate) fn read(bytes: Vec<u8>, out: &mut Written) -> Result<(u32, u32), Problem> {
    let pdf = guarded(|| Pdf::new(bytes))
        .ok_or(INVALID)?
        .map_err(|error| match error {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => LOCKED,
            _ => INVALID,
        })?;
    let count = guarded(|| pdf.pages().len()).ok_or(INVALID)?;
    if count == 0 {
        return Err(INVALID);
    }
    let started = Instant::now();
    let mut readable = 0;
    for index in 0..count {
        if started.elapsed() > PATIENCE {
            out.line(&format!(
                "[Pages {} to {count} are not here: the file takes too long to read]",
                index + 1
            ));
            break;
        }
        out.line(&format!("--- Page {} of {count} ---", index + 1));
        // A damaged page costs itself, not the file.
        let page = guarded(|| pdf.pages().get(index).map(|page| page_text(&pdf, page)));
        match page.flatten() {
            Some(Ok(text)) => {
                readable += 1;
                out.line(&text);
            }
            Some(Err(why)) => out.line(why),
            None => out.line("[This page is damaged and cannot be read]"),
        }
        if out.is_full() {
            break;
        }
    }
    Ok((count as u32, readable))
}

/// Runs `work`, which a damaged file may trip up.
fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok()
}

fn page_text(pdf: &Pdf, page: &Page) -> Result<String, &'static str> {
    let (width, height) = page.render_dimensions();
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        &cache,
        pdf.xref(),
        InterpreterSettings::default(),
    );
    let mut reader = Reader {
        paper: Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        ..Default::default()
    };
    interpret_page(page, &mut context, &mut reader);
    reader.text()
}

/// Takes down the letters of a page, and the lines that tell a table from columns of text.
#[derive(Default)]
struct Reader {
    paper: Rect,
    letters: Vec<Letter>,
    rules: Vec<Rule>,
    unknown: usize,
    pictures: usize,
}

impl Reader {
    /// The page as text, or why there is none.
    fn text(self) -> Result<String, &'static str> {
        let read = self.letters.iter().filter(|l| !l.is_space()).count();
        let unreadable = self.unknown as f32 > UNKNOWN * (self.unknown + read) as f32;
        if unreadable {
            return Err(
                "[The letters on this page have no text behind them; it can only be looked at]",
            );
        }
        if read == 0 {
            return Err(if self.pictures > 0 {
                "[No text on this page: it is a picture, such as a scan]"
            } else {
                "[No text on this page]"
            });
        }
        Ok(layout::text(self.letters, &self.rules))
    }
}

impl Device<'_> for Reader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for glyph in run.glyphs() {
            if self.letters.len() >= MAX_LETTERS {
                return;
            }
            let place = props.transform * glyph.transform();
            let at = place * Point::ZERO;
            if !at.is_finite() || !self.paper.inflate(2.0, 2.0).contains(at) {
                continue;
            }
            let text = match glyph.as_unicode() {
                Some(BfString::Char(letter)) => letter.to_string(),
                Some(BfString::String(text)) => text,
                None => {
                    self.unknown += 1;
                    continue;
                }
            };
            let advance = match &**glyph {
                Glyph::Outline(glyph) => glyph.advance_width(),
                Glyph::Type3(glyph) => glyph.advance_width(),
            };
            let end = place * Point::new(f64::from(advance.unwrap_or(500.0)), 0.0);
            let size = (place * Point::new(0.0, 1000.0) - at).hypot();
            self.letters.push(Letter {
                at,
                end,
                size,
                upright: run.writing_mode() == WritingMode::Vertical,
                text,
            });
        }
    }

    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'_>, mode: &DrawMode) {
        // A drawing of many strokes in one path is no table.
        if self.rules.len() < MAX_RULES && path.elements().len() <= 64 {
            let bounds = props.transform.transform_rect_bbox(path.bounding_box());
            if bounds.is_finite() {
                let stroked = matches!(mode, DrawMode::Stroke(_) | DrawMode::FillAndStroke(..));
                self.rules.extend(Rule::of(bounds, stroked));
            }
        }
    }

    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {
        self.pictures += 1;
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn pop_clip(&mut self) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'_>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests {
    use crate::{DocumentKind, minimal_pdf, read};

    // Failure cases: a file cut short or with a wrong byte takes the app down with it.
    #[test]
    fn a_damaged_file_is_read_or_refused() {
        let whole = minimal_pdf("Hello page");
        let read = |bytes: &[u8]| read(std::io::Cursor::new(bytes), None, 1000);
        let document = read(&whole).unwrap().unwrap();
        assert_eq!(document.kind, DocumentKind::Pdf);
        assert_eq!((document.page_count, document.has_text), (Some(1), true));
        assert_eq!(document.text, "--- Page 1 of 1 ---\nHello page");
        let blank = read(&minimal_pdf(" ")).unwrap().unwrap();
        assert!(!blank.has_text);
        assert_eq!(blank.text, "--- Page 1 of 1 ---\n[No text on this page]");
        for at in (0..whole.len()).filter(|&at| at < 16 || at + 16 >= whole.len() || at % 13 == 0) {
            let _ = read(&whole[..at]);
            let mut wrong = whole.clone();
            wrong[at] ^= 0x15;
            let _ = read(&wrong);
        }
    }
}
