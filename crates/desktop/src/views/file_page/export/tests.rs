//! Export in the app: which types a kind offers, and that the file holds what is on the screen.
use std::io::{Cursor, Read as _};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

use super::super::{FileKind, FilePage};
use super::{Format, without};
use crate::client::ApiClient;
use crate::state::AppState;

struct Opened {
    page: Entity<FilePage>,
    /// Where the exports go.
    out: tempfile::TempDir,
    folder: PathBuf,
    _runtime: tokio::runtime::Runtime,
}

impl Opened {
    /// Opens the first of `files`, which lie in a folder of their own.
    fn open<'a>(
        cx: &'a mut TestAppContext,
        folder: &str,
        files: &[(&str, &str)],
    ) -> (Self, &'a mut VisualTestContext) {
        // Nothing listens there: My Space needs no server.
        let api = ApiClient::new("http://127.0.0.1:1", &"67".repeat(32)).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let space = runtime.block_on(async { api.personal_space().await.unwrap().id });
        let path = format!("{folder}/{}", files[0].0);
        let folder = api.local_space_path(&space, "").unwrap().join(folder);
        for (name, text) in files {
            let file = folder.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        cx.executor().allow_parking();
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            cx.new(|_| {
                let mut state = AppState::new_idle();
                state.api = Some(std::sync::Arc::new(api));
                state
            })
        });
        let (page, cx) = cx.add_window_view(|window, cx| {
            let kind = FileKind::from_name(&path);
            FilePage::new(state, space, path, kind, window, cx)
        });
        let opened = Self {
            page,
            out: tempfile::tempdir().unwrap(),
            folder,
            _runtime: runtime,
        };
        opened.wait(cx, "the file", |page| page.document.is_loaded());
        (opened, cx)
    }

    /// Runs the page until `ready`: files are read and written on the app's own threads.
    fn wait(&self, cx: &mut VisualTestContext, what: &str, ready: impl Fn(&FilePage) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if self.page.read_with(cx, |page, _| ready(page)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn formats(&self, cx: &VisualTestContext) -> Vec<&'static str> {
        self.page.read_with(cx, |page, _| {
            let formats = page.export_formats();
            formats.into_iter().map(|(_, label)| label).collect()
        })
    }

    /// Exports into the file `name`, or gives up the choice of one.
    fn export(
        &self,
        cx: &mut VisualTestContext,
        format: Format,
        name: Option<&str>,
    ) -> Option<Vec<u8>> {
        self.page
            .update_in(cx, |page, window, cx| page.export(format, window, cx));
        self.page
            .read_with(cx, |page, _| assert!(page.export.is_running()));
        let file = name.map(|name| self.out.path().join(name));
        cx.simulate_new_path_selection(|_| file.clone());
        self.wait(cx, "the export", |page| !page.export.is_running());
        std::fs::read(file?).ok()
    }

    fn said(&self, cx: &VisualTestContext) -> Option<(String, bool)> {
        self.page.read_with(cx, |page, _| page.export.said.clone())
    }
}

/// A part of an Office file.
fn part(file: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    let mut text = String::new();
    let mut part = zip.by_name(name).unwrap();
    part.read_to_string(&mut text).unwrap();
    text
}

// Failure cases: what is typed and not saved yet is not in the file, or a table past what the page
// holds ends in the middle.
#[gpui::test]
fn a_table_leaves_as_it_is_on_the_screen(cx: &mut TestAppContext) {
    let shop = "Item,Price\nDesk,120\nAll,=B2*2\n";
    let (opened, cx) = Opened::open(cx, "export-table", &[("Shop.csv", shop)]);
    let formats = ["Excel (.xlsx)", "Results without formulas (.csv)"];
    assert_eq!(opened.formats(cx), formats);
    opened.page.update_in(cx, |page, window, cx| {
        page.switch_table_source(window, cx);
        let input = page.document.input.clone().unwrap();
        let typed = shop.replace("120", "150");
        input.update(cx, |input, cx| input.set_value(typed, window, cx));
    });
    let excel = opened.export(cx, Format::Excel, Some("a.xlsx")).unwrap();
    let cells = part(&excel, "xl/worksheets/sheet1.xml");
    assert!(cells.contains("<f>B2*2</f><v>300</v>"), "{cells}");
    let results = opened.export(cx, Format::Results, Some("a.csv")).unwrap();
    let results = String::from_utf8(results).unwrap();
    assert_eq!(results, "Item,Price\nDesk,150\nAll,300\n");
    assert_eq!(opened.said(cx), None);
}

#[gpui::test]
fn a_table_the_page_holds_in_part_leaves_whole(cx: &mut TestAppContext) {
    let mut long = "Item,Price\n".to_owned();
    while long.len() < 9 * 1024 * 1024 {
        long.push_str(&"A desk for the room at the end of the hall,1\n".repeat(1_000));
    }
    long.push_str("Last,2\n");
    let (opened, cx) = Opened::open(cx, "export-long", &[("Long.csv", &long)]);
    let partial = opened
        .page
        .read_with(cx, |page, _| page.document.is_partial());
    assert!(partial);
    let results = opened.export(cx, Format::Results, Some("a.csv")).unwrap();
    assert!(results == long.as_bytes(), "{} bytes", results.len());
}

// Failure cases: the picture beside the document is not found, the front matter stands in the
// text, or a picture is lost without a word.
#[gpui::test]
fn a_document_leaves_with_its_pictures(cx: &mut TestAppContext) {
    let text = "---\ntitle: Kế hoạch\n---\nChào\n\n![Hình](img/b.svg) ![Thiếu](img/no.png)\n";
    let drawing = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"/>";
    let files = [("Plan.md", text), ("img/b.svg", drawing)];
    let (opened, cx) = Opened::open(cx, "export-doc", &files);
    assert_eq!(opened.formats(cx)[0], "Word (.docx)");
    let word = opened.export(cx, Format::Word, Some("a.docx")).unwrap();
    let body = part(&word, "word/document.xml");
    for text in [">Kế hoạch</w:t>", ">Chào</w:t>", "descr=\"Hình\""] {
        assert!(body.contains(text), "{text}\n{body}");
    }
    // 40 pixels, though it is drawn much larger.
    assert!(body.contains("<wp:extent cx=\"381000\""), "{body}");
    assert!(!body.contains("title:"), "{body}");
    let note = "Exported without img/no.png, which could not be read.";
    assert_eq!(opened.said(cx), Some((note.to_owned(), false)));
}

#[gpui::test]
fn a_page_leaves_with_its_files_and_what_it_keeps(cx: &mut TestAppContext) {
    let files = [
        (
            "Plan.html",
            "<link rel=stylesheet href=look.css><h1>Plan</h1>",
        ),
        ("look.css", "h1 { color: teal }"),
        ("Plan.data.json", "{ \"done\": [1, 2] }"),
    ];
    let (opened, cx) = Opened::open(cx, "export-page", &files);
    let format = "One file with all it loads (.html)";
    assert_eq!(opened.formats(cx)[0], format);
    let page = opened.export(cx, Format::Page, Some("a.html")).unwrap();
    let page = String::from_utf8(page).unwrap();
    assert!(!page.contains("look.css"), "{page}");
    assert!(page.contains("\"done\":\"[1,2]\""), "{page}");
    assert_eq!(opened.said(cx), None);
}

// Failure cases: the menu stays locked after the choice of a file is given up, or a file that
// cannot be written is lost without a word.
#[gpui::test]
fn an_export_that_does_not_happen_leaves_the_menu_as_it_was(cx: &mut TestAppContext) {
    let (opened, cx) = Opened::open(cx, "export-none", &[("A.csv", "a\n1\n")]);
    assert_eq!(opened.export(cx, Format::Excel, None), None);
    assert_eq!(opened.said(cx), None);
    opened.export(cx, Format::Excel, Some("gone/a.xlsx"));
    let (said, wrong) = opened.said(cx).unwrap();
    assert!(
        wrong && said.starts_with("Could not export A.xlsx: "),
        "{said}"
    );
    assert!(opened.export(cx, Format::Excel, Some("a.xlsx")).is_some());
    assert_eq!(opened.said(cx), None);
    std::fs::remove_dir_all(&opened.folder).unwrap();
}

#[gpui::test]
fn plain_text_has_no_other_type(cx: &mut TestAppContext) {
    let (opened, cx) = Opened::open(cx, "export-text", &[("a.txt", "a")]);
    assert!(opened.formats(cx).is_empty());
}

#[test]
fn many_missing_files_are_counted() {
    let names = |count: usize| (1..=count).map(|n| format!("{n}.png")).collect::<Vec<_>>();
    assert_eq!(without(&[]), None);
    assert_eq!(
        without(&names(5)).unwrap(),
        "Exported without 1.png, 2.png, 3.png and 2 more, which could not be read."
    );
}
