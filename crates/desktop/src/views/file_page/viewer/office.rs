//! An Office or iWork file as macOS shows it: Quick Look draws it in the page, live, with its own
//! scrolling, slides and sheets. Elsewhere the page says so and opens the file in its own app.

#[cfg(target_os = "macos")]
mod mac;

use std::{
    fs::File,
    io::{Read as _, Seek as _, SeekFrom},
    path::{Path, PathBuf},
};

use gpui::{AnyElement, Context, Window};

use super::FilePage;
#[cfg(target_os = "macos")]
use super::Shown;
use crate::models::spaces::human_size;
use crate::theme::RushTheme;

/// Where a zip's closing record is looked for: it is 22 bytes, then a comment of up to 64 KiB.
const ZIP_END: u64 = 22 + 65_535;

/// The file as it was last read.
pub(super) struct Office {
    file: PathBuf,
    bytes: u64,
}

/// Looks whether the file can be shown. Quick Look itself reads it.
pub(super) fn read(file: &Path, bytes: u64) -> Result<Office, String> {
    if !cfg!(target_os = "macos") {
        return Err("Office files show here in the macOS app.".into());
    }
    match is_whole(file, bytes) {
        Ok(true) => Ok(Office {
            file: file.to_owned(),
            bytes,
        }),
        Ok(false) => Err("This file is damaged, or still being written.".into()),
        Err(error) => Err(format!("This file can't be read: {error}")),
    }
}

/// The newer formats are zips, whose last record is written last. The rest are taken as they are.
fn is_whole(file: &Path, bytes: u64) -> std::io::Result<bool> {
    let mut file = File::open(file)?;
    let mut start = [0; 4];
    if bytes < 4 {
        return Ok(false);
    }
    file.read_exact(&mut start)?;
    if start != *b"PK\x03\x04" {
        return Ok(true);
    }
    file.seek(SeekFrom::Start(bytes.saturating_sub(ZIP_END)))?;
    let mut end = Vec::new();
    file.take(ZIP_END).read_to_end(&mut end)?;
    Ok(end.windows(4).any(|record| record == b"PK\x05\x06"))
}

pub(super) struct OfficeView {
    office: Office,
    #[cfg(target_os = "macos")]
    preview: Option<mac::Preview>,
    /// The file changed since Quick Look drew it.
    stale: bool,
}

impl OfficeView {
    pub(super) fn new(office: Office) -> Self {
        Self {
            office,
            #[cfg(target_os = "macos")]
            preview: None,
            stale: false,
        }
    }

    pub(super) fn changed(&mut self, office: Office) {
        // Under another name it is another item to Quick Look.
        if office.file != self.office.file {
            *self = Self::new(office);
            return;
        }
        self.office = office;
        self.stale = true;
    }

    pub(super) fn facts(&self) -> Vec<String> {
        vec![human_size(self.office.bytes)]
    }
}

impl FilePage {
    pub(super) fn render_office(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[cfg(target_os = "macos")]
        if let Shown::Office(view) = &mut self.viewer.shown {
            if let Some(preview) = &view.preview {
                if std::mem::take(&mut view.stale) {
                    preview.refresh();
                }
                return preview.element(&rush, cx);
            }
            // A view joins the window between two pictures of it, never while one is drawn.
            cx.defer_in(window, Self::start_preview);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = window;
        self.render_unread(rush, cx)
    }

    #[cfg(target_os = "macos")]
    fn start_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Shown::Office(view) = &mut self.viewer.shown else {
            return;
        };
        if view.preview.is_some() {
            return;
        }
        match mac::Preview::new(&view.office.file, window, cx) {
            Ok(preview) => {
                view.preview = Some(preview);
                view.stale = false;
            }
            Err(error) => {
                self.viewer.shown = Shown::Nothing;
                self.viewer.error = Some(format!("Quick Look could not show it: {error}."));
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure case: a presentation is shown while it is half copied, and Quick Look says it is
    // broken for good.
    #[test]
    fn a_file_still_being_written_waits() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Plan.pptx");
        let whole = |content: &[u8]| {
            std::fs::write(&file, content).unwrap();
            is_whole(&file, content.len() as u64).unwrap()
        };
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend([7; 200_000]);
        assert!(!whole(&zip));
        zip.extend(b"PK\x05\x06");
        zip.extend([0; 18]);
        assert!(whole(&zip));
        // An older format, and one with a password, are not zips.
        assert!(whole(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"));
        assert!(!whole(b""));
        assert!(is_whole(&dir.path().join("gone.docx"), 10).is_err());
    }
}
