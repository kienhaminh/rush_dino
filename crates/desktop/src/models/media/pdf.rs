//! A PDF's pages as pictures, drawn one at a time as they are needed.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::Arc,
};

use gpui::RenderImage;
use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{LoadPdfError, Pdf},
    vello_cpu::color::palette::css::WHITE,
};
use image::RgbaImage;

/// The largest file read: past this the default app opens it.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The widest and tallest a page is drawn, whatever the zoom.
const MAX_SIDE: f32 = 4096.0;

pub struct Document {
    pdf: Pdf,
    /// Each page's width and height, in points.
    pub pages: Vec<(f32, f32)>,
    pub bytes: u64,
}

/// Reads the PDF at `path`.
pub fn read(path: &Path) -> Result<Document, String> {
    let bytes = std::fs::metadata(path)
        .map_err(|e| format!("Could not read the PDF: {e}"))?
        .len();
    if bytes > MAX_BYTES {
        return Err("This PDF is too large to show here.".into());
    }
    let data = std::fs::read(path).map_err(|e| format!("Could not read the PDF: {e}"))?;
    of(data)
}

/// Reads the PDF in `data`.
pub fn of(data: Vec<u8>) -> Result<Document, String> {
    let bytes = data.len() as u64;
    guarded(|| {
        let pdf = Pdf::new(data).map_err(|error| match error {
            LoadPdfError::Decryption(_) => "This PDF is locked with a password.".to_owned(),
            _ => "This file is not a PDF that can be read.".to_owned(),
        })?;
        let pages: Vec<_> = pdf
            .pages()
            .iter()
            .map(|page| page.render_dimensions())
            .map(|(w, h)| (w.max(1.0), h.max(1.0)))
            .collect();
        if pages.is_empty() {
            return Err("This PDF has no pages.".to_owned());
        }
        Ok(Document { pdf, pages, bytes })
    })
}

impl Document {
    /// Draws page `index` `width` pixels wide, on white paper.
    pub fn draw(&self, index: usize, width: f32) -> Result<Arc<RenderImage>, String> {
        self.picture(index, width).map(super::picture::drawable)
    }

    /// Page `index` as [`draw`](Self::draw) shows it, as a picture to send.
    pub fn picture(&self, index: usize, width: f32) -> Result<RgbaImage, String> {
        let (own_width, own_height) = *self.pages.get(index).ok_or("No such page.")?;
        let scale = (width / own_width)
            .min(MAX_SIDE / own_width)
            .min(MAX_SIDE / own_height);
        guarded(|| {
            let page = self.pdf.pages().get(index).ok_or("No such page.")?;
            let paper = hayro::render(
                page,
                &RenderCache::new(),
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                },
            );
            let (width, height) = (u32::from(paper.width()), u32::from(paper.height()));
            RgbaImage::from_raw(width, height, paper.data_as_u8_slice().to_vec())
                .ok_or_else(|| "Could not draw this page.".to_owned())
        })
    }
}

/// A damaged file may still trip the reader up; that costs the page, not the app.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("This PDF is damaged and can't be shown.".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pages: a red square at the top left of an A6-like page, then an empty wide one.
    fn sample() -> Vec<u8> {
        let ink = "1 0 0 rg 0 150 50 50 re f";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Contents 5 0 R >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 100] >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{ink}\nendstream", ink.len()),
        ];
        let mut pdf = "%PDF-1.4\n".to_owned();
        let mut offsets = Vec::new();
        for (ix, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", ix + 1));
        }
        let start = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }

    // Failure cases: a page is drawn upside down, in blue for red, at the wrong width, or on
    // see-through paper that shows the page behind it.
    #[test]
    fn pages_are_drawn_the_right_way_up_on_white_paper() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("two.pdf");
        std::fs::write(&path, sample()).unwrap();
        let document = read(&path).unwrap();
        assert_eq!(document.pages, [(100.0, 200.0), (300.0, 100.0)]);
        let page = document.draw(0, 200.0).unwrap();
        assert_eq!((page.size(0).width.0, page.size(0).height.0), (200, 400));
        let at = |x: usize, y: usize| {
            let from = (y * 200 + x) * 4;
            page.as_bytes(0).unwrap()[from..from + 4].to_vec()
        };
        assert_eq!(at(20, 20), [0, 0, 255, 255], "red, blue first");
        assert_eq!(at(180, 380), [255, 255, 255, 255]);
        assert!(document.draw(2, 200.0).is_err());
    }

    #[test]
    fn a_file_that_is_no_pdf_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fake.pdf");
        std::fs::write(&path, b"hello").unwrap();
        assert!(read(&path).is_err());
    }
}
