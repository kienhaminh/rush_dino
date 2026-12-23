//! The Space files a widget's tables and charts read. Each file is read when the widget
//! first draws, and again after Reset, straight from the Space folder on this computer.

use std::rc::Rc;

use gpui::App;
use rushdino_widgets::data::{self, DataTable};
use rushdino_widgets::links::{SpaceFile, data_file};

use crate::models::{sheet::given, spaces::FileKind};

#[derive(Clone)]
pub enum SourceState {
    Loading,
    Ready(Rc<DataTable>),
    /// A sentence that says which file and why.
    Failed(String),
}

/// Reads the file `link` names, then hands its rows, or why they could not be read, to `done`.
/// The read starts after the current update, so `done` never runs inside the caller's.
pub fn load(link: &str, cx: &mut App, done: impl FnOnce(SourceState, &mut App) + 'static) {
    let link = link.to_owned();
    cx.defer(move |cx| start(&link, cx, done));
}

fn start(link: &str, cx: &mut App, done: impl FnOnce(SourceState, &mut App) + 'static) {
    let file = match data_file(link) {
        Ok(file) => file,
        Err(err) => return done(SourceState::Failed(err), cx),
    };
    #[cfg(feature = "visual-snapshot")]
    if let Some(text) = fixture_text(link) {
        return done(state_of(&file, Ok(text)), cx);
    }
    crate::views::links::read_space_text(
        file.space_id.clone(),
        file.path.clone(),
        cx,
        move |text, cx| done(state_of(&file, text), cx),
    );
}

fn state_of(file: &SpaceFile, text: Result<String, String>) -> SourceState {
    let name = file.name();
    match text {
        Err(reason) => SourceState::Failed(format!("Couldn't read {name}: {reason}.")),
        Ok(text) => match data::read(&file.path, &numbers(file, text)) {
            Ok(table) => SourceState::Ready(Rc::new(table)),
            Err(reason) => SourceState::Failed(format!("{name} {reason}.")),
        },
    }
}

/// A table with formulas is drawn from what they give.
fn numbers(file: &SpaceFile, text: String) -> String {
    match FileKind::from_name(&file.path) {
        FileKind::Table => given::calculated(&text).unwrap_or(text),
        _ => text,
    }
}

/// What a file's rows cannot give a node, as a sentence: `sales.csv has no column `x`.`
pub fn content_error(link: &str, reason: &str) -> String {
    let name = rushdino_widgets::links::space_file(link)
        .map(|file| file.name().to_owned())
        .unwrap_or_else(|| "The file".to_owned());
    format!("{name} {reason}.")
}

#[cfg(feature = "visual-snapshot")]
static FIXTURES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Gives a capture scene a file's text without a Space folder.
#[cfg(feature = "visual-snapshot")]
pub fn fixture_source(link: &str, text: &str) {
    let mut fixtures = FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    fixtures.retain(|(known, _)| known != link);
    fixtures.push((link.to_owned(), text.to_owned()));
}

#[cfg(feature = "visual-snapshot")]
fn fixture_text(link: &str) -> Option<String> {
    let fixtures = FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    fixtures
        .iter()
        .find(|(known, _)| known == link)
        .map(|(_, text)| text.clone())
}

#[cfg(test)]
mod tests {
    use super::{SourceState, content_error, state_of};
    use rushdino_widgets::links::space_file;

    #[test]
    fn a_file_reads_as_rows_or_as_a_sentence_naming_it() {
        let file = space_file("rushdino://space/s1/reports%2Fsales.csv").expect("a Space file");
        let SourceState::Ready(table) = state_of(&file, Ok("month,revenue\nJul,12\n".into()))
        else {
            panic!("rows expected");
        };
        assert_eq!(table.columns, ["month", "revenue"]);
        let formulas = "month,revenue\nJul,12\nAug,=B2*2\n";
        let SourceState::Ready(table) = state_of(&file, Ok(formulas.into())) else {
            panic!("rows expected");
        };
        assert_eq!(table.rows[1][1].to_string(), "24");
        let SourceState::Failed(unread) =
            state_of(&file, Err("the server is not connected".into()))
        else {
            panic!("a failure expected");
        };
        assert_eq!(
            unread,
            "Couldn't read sales.csv: the server is not connected."
        );
        let SourceState::Failed(empty) = state_of(&file, Ok(String::new())) else {
            panic!("a failure expected");
        };
        assert_eq!(empty, "sales.csv is empty.");
        assert_eq!(
            content_error("rushdino://space/s1/sales.csv", "has no column `week`"),
            "sales.csv has no column `week`."
        );
    }
}
