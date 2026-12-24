//! What a document, a table or a page is exported as. All of it is what is on the screen, with
//! edits that are not saved, or the earlier version that is looked at.
use std::cell::RefCell;
use std::path::PathBuf;

use futures::FutureExt as _;
use gpui::{App, Context, SharedString};

use super::markdown;
use crate::client::PageHost;
use crate::models::export::{docx, page, paper, xlsx};
use crate::models::media::picture::svg_as_png;
use crate::models::sheet::given;
use crate::models::spaces::{FileKind, file_name, file_stem, is_page};
use crate::views::file_page::FilePage;
use crate::views::file_page::export::{Export, Exported, Format, Written, off_thread, without};
use crate::views::file_page::table::READ_AT_MOST;
use crate::web_page::{self, LookAt, PAPER_WIDTH, PageSource, RUNS, Take};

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

/// The title a document shows above its text, and the text.
fn titled(source: &str) -> (Option<String>, &str) {
    let (_, text) = markdown::parts(source);
    let title = markdown::frontmatter_meta(source).title;
    let title = title.filter(|_| !markdown::body_starts_with_h1(text));
    (title, text)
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
                    true => "Results without formulas (.tsv)",
                    false => "Results without formulas (.csv)",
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
                let written = off_thread(move || workbook(whole, &title)).boxed();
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
            let source = whole.read()?;
            let (title, text) = titled(&source);
            let missing = RefCell::new(Vec::new());
            let read = |address: &str| {
                let file = markdown::linked_file(&path, address)?;
                let (bytes, kind) = files.read(&file)?;
                if !kind.starts_with("image/svg") {
                    return Some((bytes, None));
                }
                let (png, size) = svg_as_png(&bytes, &svg).ok()?;
                Some((png, Some(size)))
            };
            let bytes = docx::document(title.as_deref(), text, &|address| {
                let picture = read(address);
                if picture.is_none() {
                    missing.borrow_mut().push(address.to_owned());
                }
                picture
            })?;
            let note = without(&missing.into_inner());
            Ok(Exported { bytes, note })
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
        // Beside the document, where the pictures it names are found from.
        let source = PageSource::frame(files, format!("{}.html", self.path));
        let at = LookAt {
            take: Take::Paper,
            ..LookAt::window(PAPER_WIDTH, 700, 0)
        };
        Ok(async move {
            let page = off_thread(move || {
                let source = whole.read()?;
                let (title, text) = titled(&source);
                Ok(paper::html(title.as_deref(), text))
            });
            let seen = web_page::look(source, page.await?, at).await?;
            let missing = seen.told.and_then(|told| serde_json::from_str(&told).ok());
            Ok(Exported {
                bytes: seen.picture,
                note: without(&missing.unwrap_or_else(Vec::new)),
            })
        })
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
        let at = LookAt {
            take: Take::Sheet,
            ..LookAt::window(self.width.round().max(1.0) as u32, 800, 0)
        };
        Ok(async move {
            if let Some(running) = running {
                return running.await.map(Exported::from);
            }
            let text = off_thread(move || whole.read()).await?;
            let seen = web_page::look(PageSource::page(host), text, at).await?;
            Ok(seen.picture.into())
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

fn worked_out(
    whole: Whole,
) -> Result<(crate::models::sheet::Sheet, crate::models::sheet::Results), String> {
    given::worked_out(&whole.read()?, READ_AT_MOST)
        .ok_or_else(|| "its formulas take too long to work out".to_owned())
}

fn workbook(whole: Whole, name: &str) -> Written {
    let (sheet, results) = worked_out(whole)?;
    xlsx::workbook(&sheet, &results, name).map(Exported::from)
}

fn results(whole: Whole) -> Written {
    let (sheet, results) = worked_out(whole)?;
    Ok(sheet.write_calculated(&results).into_bytes().into())
}
