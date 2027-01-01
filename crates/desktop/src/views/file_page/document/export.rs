//! What a document, a table or a page is exported as. All of it is what is on the screen, with
//! edits that are not saved, or the earlier version that is looked at.
use std::path::PathBuf;

use futures::FutureExt as _;
use gpui::{App, Context, SharedString};

use crate::client::PageHost;
use crate::models::export::page;
use crate::models::spaces::{FileKind, file_name, file_stem, is_page};
use crate::runtime::exports::{self, Exported, Written, off_thread, without};
use crate::runtime::sandbox::RUNS;
use crate::views::file_page::FilePage;
use crate::views::file_page::export::{Export, Format};

/// The largest file read whole when the page holds only its start.
const LARGEST: u64 = 64 * 1024 * 1024;

/// All of a file's text.
enum Whole {
    Here(SharedString),
    /// The page holds only its start.
    InFile(PathBuf),
}

impl Whole {
    fn read(self) -> Result<String, String> {
        let file = match self {
            Self::Here(text) => return Ok(text.into()),
            Self::InFile(file) => file,
        };
        let size = std::fs::metadata(&file).map_err(|error| error.to_string())?;
        if size.len() > LARGEST {
            return Err(format!("it is over {} MB", LARGEST / 1024 / 1024));
        }
        std::fs::read_to_string(file).map_err(|error| error.to_string())
    }
}

impl FilePage {
    pub(in super::super) fn document_formats(&self) -> Vec<(Format, &'static str)> {
        if !self.document.is_loaded() {
            return Vec::new();
        }
        let pdf = RUNS.then_some((Format::Pdf, "PDF (.pdf)"));
        match self.kind {
            FileKind::Table => {
                let tabs = self.path.to_ascii_lowercase().ends_with(".tsv");
                let results = match tabs {
                    true => "Results Without Formulas (.tsv)",
                    false => "Results Without Formulas (.csv)",
                };
                vec![(Format::Excel, "Excel (.xlsx)"), (Format::Results, results)]
            }
            FileKind::Doc => [(Format::Word, "Word (.docx)")]
                .into_iter()
                .chain(pdf)
                .collect(),
            _ if is_page(&self.path) => [(Format::Page, "One file with all it loads (.html)")]
                .into_iter()
                .chain(pdf)
                .collect(),
            _ => Vec::new(),
        }
    }

    fn whole(&self, cx: &App) -> Result<Whole, String> {
        if let Some(earlier) = self.document.earlier_text() {
            return Ok(Whole::Here(earlier.to_owned().into()));
        }
        if self.document.is_partial() {
            let file = self.local_file(cx).ok_or("The file is not here.")?;
            return Ok(Whole::InFile(file));
        }
        let text = self.document.text(cx).ok_or("The file is not read yet.")?;
        Ok(Whole::Here(text))
    }

    pub(in super::super) fn export_document(
        &mut self,
        format: Format,
        cx: &mut Context<Self>,
    ) -> Result<Export, String> {
        self.close_cell(cx);
        let whole = self.whole(cx)?;
        let path = self.path.clone();
        let stem = file_stem(&path).to_owned();
        let (name, written) = match (format, self.kind) {
            (Format::Excel, _) => {
                let title = stem.clone();
                let written = off_thread(move || exports::workbook(&whole.read()?, &title)).boxed();
                (format!("{stem}.xlsx"), written)
            }
            (Format::Results, _) => {
                let ending = file_name(&path)
                    .rsplit_once('.')
                    .map_or("csv", |name| name.1);
                let name = format!("{stem} results.{ending}");
                (name, off_thread(move || results(whole)).boxed())
            }
            (Format::Word, _) => {
                let written = self.write_word(whole, cx)?.boxed();
                (format!("{stem}.docx"), written)
            }
            (Format::Pdf, FileKind::Doc) => {
                let written = self.write_paper(whole, cx)?.boxed();
                (format!("{stem}.pdf"), written)
            }
            (Format::Pdf, _) => {
                let written = self.write_sheet(whole, cx)?.boxed();
                (format!("{stem}.pdf"), written)
            }
            _ => {
                let written = self.write_page(whole, cx)?.boxed();
                (format!("{stem}.html"), written)
            }
        };
        Ok(Export { name, written })
    }

    fn write_word(
        &self,
        whole: Whole,
        cx: &App,
    ) -> Result<impl Future<Output = Written> + use<>, String> {
        let api = self.api(cx).ok_or("RushDino is not connected.")?;
        let files = api.canvas_files(&self.space_id).map_err(|e| e.message)?;
        let (path, svg) = (self.path.clone(), cx.svg_renderer());
        Ok(off_thread(move || {
            exports::word(&files, &path, &whole.read()?, &svg)
        }))
    }

    /// The document on sheets of A4.
    fn write_paper(
        &self,
        whole: Whole,
        cx: &App,
    ) -> Result<impl Future<Output = Written> + use<>, String> {
        let api = self.api(cx).ok_or("RushDino is not connected.")?;
        let files = api.canvas_files(&self.space_id).map_err(|e| e.message)?;
        Ok(exports::paper(files, self.path.clone(), move || {
            whole.read()
        }))
    }

    fn host(&self, cx: &App) -> Result<PageHost, String> {
        let api = self.api(cx).ok_or("RushDino is not connected.")?;
        let runtime = self.app_state.read(cx).runtime().handle().clone();
        api.space_page_host(&self.space_id, &self.path, runtime)
            .map_err(|error| error.message)
    }

    /// The page on one long sheet, as wide as it is here.
    fn write_sheet(
        &self,
        whole: Whole,
        cx: &App,
    ) -> Result<impl Future<Output = Written> + use<>, String> {
        let host = self.host(cx)?;
        // It saves nothing meanwhile.
        host.earlier(true);
        #[cfg(target_os = "macos")]
        let running = match &whole {
            Whole::Here(text) => self.running_sheet(text),
            Whole::InFile(_) => None,
        };
        #[cfg(not(target_os = "macos"))]
        let running: Option<futures::future::Ready<Result<Vec<u8>, String>>> = None;
        let width = self.width.round().max(1.0) as u32;
        Ok(async move {
            if let Some(running) = running {
                return running.await.map(Exported::from);
            }
            let text = off_thread(move || whole.read()).await?;
            exports::sheet(host, text, width).await
        })
    }

    /// The page with all it loads and what it keeps, in one file.
    fn write_page(
        &self,
        whole: Whole,
        cx: &App,
    ) -> Result<impl Future<Output = Written> + use<>, String> {
        let host = self.host(cx)?;
        #[cfg(target_os = "macos")]
        let asked = self.asked_for();
        #[cfg(not(target_os = "macos"))]
        let asked: Vec<String> = Vec::new();
        Ok(off_thread(move || {
            let files = host.files();
            let kept = host.kept()?;
            let text = whole.read()?;
            let alone = page::alone(host.page(), &text, &kept, &asked, &|path| files.read(path))?;
            Ok(Exported {
                bytes: alone.text.into_bytes(),
                note: without(&alone.missing),
            })
        }))
    }
}

fn results(whole: Whole) -> Written {
    let (sheet, results) = exports::worked_out(&whole.read()?)?;
    Ok(sheet.write_calculated(&results).into_bytes().into())
}
