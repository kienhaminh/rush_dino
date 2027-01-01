//! A file of My Space as another kind of file: what the Export menu saves, and what a bot gets
//! when it copies a file to a name with another ending.
use std::cell::RefCell;

use futures::{StreamExt as _, TryStreamExt as _};
use gpui::SvgRenderer;

use crate::client::{PageFiles, PageHost};
use crate::models::canvas::{FrameKind, FrameSize, deck::Deck, markup};
use crate::models::export::pptx::{self, Slide};
use crate::models::export::{docx, paper, xlsx};
use crate::models::markdown;
use crate::models::media::picture::svg_as_png;
use crate::models::sheet::{READ_AT_MOST, Results, Sheet, given};
use crate::models::spaces::file_name;
use crate::runtime::sandbox::{self, LookAt, PAPER_WIDTH, PageSource, Seen, Take};

/// Frames drawn at once.
const FRAMES_AT_ONCE: usize = 3;
/// How much larger than the frame a picture of it is, on every screen.
const SHARP: f64 = 2.0;

/// A written file, and what there is to say about it.
#[derive(Debug)]
pub struct Exported {
    pub bytes: Vec<u8>,
    pub note: Option<String>,
}

impl From<Vec<u8>> for Exported {
    fn from(bytes: Vec<u8>) -> Self {
        Self { bytes, note: None }
    }
}

pub type Written = Result<Exported, String>;

/// Does what takes a while off the threads that wait for others.
pub async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| error.to_string())?
}

/// Says which files an export goes without.
pub fn without(missing: &[String]) -> Option<String> {
    const NAMED: usize = 3;
    let more = match missing.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let named = missing[..missing.len().min(NAMED)].join(", ");
    (!missing.is_empty())
        .then(|| format!("Exported without {named}{more}, which could not be read."))
}

/// `source`, the document at `path`, as a Word file with the pictures it names.
pub fn word(files: &PageFiles, path: &str, source: &str, svg: &SvgRenderer) -> Written {
    let (title, text) = markdown::titled(source);
    let missing = RefCell::new(Vec::new());
    let read = |address: &str| {
        let file = markdown::linked_file(path, address)?;
        let (bytes, kind) = files.read(&file)?;
        if !kind.starts_with("image/svg") {
            return Some((bytes, None));
        }
        let (png, size) = svg_as_png(&bytes, svg).ok()?;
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
}

/// The document at `path`, whose text `source` reads, on sheets of A4.
pub async fn paper(
    files: PageFiles,
    path: String,
    source: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> Written {
    // Beside the document, where the pictures it names are found from.
    let place = PageSource::frame(files, format!("{path}.html"));
    let at = LookAt {
        take: Take::Paper,
        ..LookAt::window(PAPER_WIDTH, 700, 0)
    };
    let page = off_thread(move || {
        let source = source()?;
        let (title, text) = markdown::titled(&source);
        Ok(paper::html(title.as_deref(), text))
    });
    let seen = sandbox::look(place, page.await?, at).await?;
    let missing = seen.told.and_then(|told| serde_json::from_str(&told).ok());
    Ok(Exported {
        bytes: seen.picture,
        note: without(&missing.unwrap_or_else(Vec::new)),
    })
}

/// A page on one long sheet, `width` pixels wide.
pub async fn sheet(page: PageHost, text: String, width: u32) -> Written {
    let at = LookAt {
        take: Take::Sheet,
        ..LookAt::window(width.max(1), 800, 0)
    };
    let seen = sandbox::look(PageSource::page(page), text, at).await?;
    Ok(seen.picture.into())
}

/// The table in `text` with what its formulas give.
pub fn worked_out(text: &str) -> Result<(Sheet, Results), String> {
    given::worked_out(text, READ_AT_MOST)
        .ok_or_else(|| "its formulas take too long to work out".to_owned())
}

/// The table in `text` as an Excel file with one sheet.
pub fn workbook(text: &str, name: &str) -> Written {
    let (sheet, results) = worked_out(text)?;
    xlsx::workbook(&sheet, &results, name).map(Exported::from)
}

/// A frame of a canvas or a slide of a deck, as it is drawn out of sight.
#[derive(Debug, Clone)]
pub struct Frame {
    pub path: String,
    pub kind: FrameKind,
    pub size: FrameSize,
    /// The text of its file.
    pub text: String,
}

/// A look for an export. The frame says how large it is.
pub fn look(take: Take) -> LookAt {
    LookAt {
        take,
        scale: match take {
            Take::Picture | Take::Words => SHARP,
            Take::Sheet | Take::Paper => 1.0,
        },
        exact: true,
        ..LookAt::window(1, 1, 0)
    }
}

/// Looks at `frame` as it runs, in a window of its own size.
pub fn draw(
    files: PageFiles,
    frame: Frame,
    at: LookAt,
) -> impl Future<Output = Result<Seen, String>> + Send + use<> {
    let text = markup::running(&frame.text, frame.kind);
    let mut name = frame.path;
    if frame.kind == FrameKind::Svg {
        // What runs is a page with the drawing in it.
        name.push_str(".html");
    }
    let at = LookAt {
        width: frame.size.width.round().max(1.0) as u32,
        height: frame.size.height.round().max(1.0) as u32,
        ..at
    };
    sandbox::look(PageSource::frame(files, name), text, at)
}

/// Looks at all of `frames`, each with what to call it when it fails.
async fn draw_all(
    files: PageFiles,
    frames: Vec<(String, Frame)>,
    at: LookAt,
) -> Result<Vec<Seen>, String> {
    let looks = frames.into_iter().map(|(name, frame)| {
        let look = draw(files.clone(), frame, at);
        async move { look.await.map_err(|error| format!("{name}: {error}")) }
    });
    let looks: Vec<_> = looks.collect();
    let looks = futures::stream::iter(looks).buffered(FRAMES_AT_ONCE);
    looks.try_collect().await
}

/// A PDF with a page for each of `frames`.
pub async fn pdf(files: PageFiles, frames: Vec<(String, Frame)>) -> Result<Vec<u8>, String> {
    let pages = draw_all(files, frames, look(Take::Sheet)).await?;
    sandbox::bind(pages.into_iter().map(|seen| seen.picture).collect())
}

/// The slides of `deck` as a PowerPoint file, with their words as text and what the speaker says.
pub async fn presentation(files: PageFiles, deck: Deck, slides: Vec<(String, Frame)>) -> Written {
    let about: Vec<(FrameSize, String)> = slides
        .iter()
        .map(|(_, slide)| {
            let notes = deck.slide(file_name(&slide.path));
            let notes = notes.map(|slide| slide.notes.clone());
            (slide.size, notes.unwrap_or_default())
        })
        .collect();
    let seen = draw_all(files, slides, look(Take::Words)).await?;
    off_thread(move || {
        let slides = seen.into_iter().zip(about).map(|(seen, (size, notes))| {
            let words = seen.told.ok_or("the words of a slide could not be read")?;
            Ok(Slide {
                size,
                picture: seen.picture,
                words: serde_json::from_str(&words).map_err(|error| error.to_string())?,
                notes,
            })
        });
        let slides = slides.collect::<Result<Vec<_>, String>>()?;
        pptx::presentation(deck.size, &slides).map(Exported::from)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_truncates_missing_file_list_past_three_names() {
        let names = |count: usize| (1..=count).map(|n| format!("{n}.png")).collect::<Vec<_>>();
        assert_eq!(without(&[]), None);
        assert_eq!(
            without(&names(5)).unwrap(),
            "Exported without 1.png, 2.png, 3.png and 2 more, which could not be read."
        );
    }
}
