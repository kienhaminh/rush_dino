//! A copy with another ending: a file of My Space made into another kind of file, as the Export
//! menu does it.
use std::collections::HashMap;

use super::changes::drawings;
use super::*;
use crate::client::PageFiles;
use crate::exports::{self, Exported, Frame, Written, off_thread};
use crate::models::canvas::{deck::Deck, parse_frame};
use crate::models::media::picture::svg_as_png;
use crate::models::spaces::{file_name, file_stem, is_page};
use crate::web_page::Take;

/// The window a page is laid out in.
const WINDOW: (u32, u32) = (1280, 800);
/// The tallest picture of a page, and up to where it is twice as sharp.
const TALLEST: u32 = 12_000;
const TALLEST_SHARP: u32 = 5_000;

/// All frames of a canvas, or the slides in the show of a deck, each with its name.
type Frames = Vec<(String, Frame)>;

fn ending(path: &str) -> String {
    let name = file_name(path).rsplit_once('.');
    name.map_or_else(String::new, |(_, ending)| ending.to_ascii_lowercase())
}

fn frames(root: &Path, path: &str) -> Result<(Frames, Option<Deck>), String> {
    let detail = local_disk::open(root, path)?;
    let mut all = Vec::new();
    for page in &detail.pages {
        let mut texts = HashMap::new();
        let mut sizes = HashMap::new();
        for frame in &page.frames {
            let text = local_disk::read_for_bot(root, &frame.path)
                .map_err(|why| format!("{}: {why}", frame.name))?;
            sizes.insert(frame.path.clone(), parse_frame(&text, frame.kind).size);
            texts.insert(frame.path.clone(), text);
        }
        for placed in detail.placed(page, &sizes) {
            let name = file_name(&placed.frame.path).to_owned();
            let slide = detail.deck.as_ref().and_then(|deck| deck.slide(&name));
            if slide.is_some_and(|slide| slide.skip) {
                continue;
            }
            let frame = Frame {
                text: texts.remove(&placed.frame.path).unwrap_or_default(),
                path: placed.frame.path,
                kind: placed.frame.kind,
                size: placed.size,
            };
            all.push((name, frame));
        }
    }
    match all.is_empty() {
        true => Err("There is nothing in it to show".into()),
        false => Ok((all, detail.deck)),
    }
}

/// The page on one picture, down to its end.
async fn picture(page: PageHost, text: String) -> Written {
    let look = |at| web_page::look(PageSource::page(page.clone()), text.clone(), at);
    let (width, height) = WINDOW;
    let first = look(LookAt::window(width, height, 0)).await?;
    let height = first.page_height.clamp(1, TALLEST);
    let mut whole = LookAt {
        width,
        height,
        ..exports::look(Take::Picture)
    };
    if height > TALLEST_SHARP {
        whole.scale = 1.0;
    }
    Ok(look(whole).await?.picture.into())
}

impl Job {
    /// Prepare exports and video projects before acquiring the lock to publish them.
    pub(super) async fn make(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
    ) -> Result<Option<Exported>, String> {
        if self.local_id.starts_with("cut:") {
            let cut = self.cut.clone().ok_or("Missing video segments")?;
            let (dir, output) = (root.to_owned(), self.path.clone());
            let project =
                off_thread(move || local_video::cut::compose(&dir, &output, &cut)).await?;
            return Ok(Some(project.into_bytes().into()));
        }
        let Some(into) = self.goes_to().filter(|_| self.local_id == "copy") else {
            return Ok(None);
        };
        let to = ending(into);
        if to == ending(&self.path) {
            return Ok(None);
        }
        let (dir, path) = (root.to_owned(), self.path.clone());
        let files = PageFiles::new(dir.clone(), "");
        let read = {
            let path = path.clone();
            move || local_disk::read_for_bot(&dir, &path)
        };
        let dir = root.to_owned();
        let made = match (FileKind::from_name(&path), to.as_str()) {
            (FileKind::Doc, "docx") => {
                off_thread(move || exports::word(&files, &path, &read()?, &drawings())).await
            }
            (FileKind::Doc, "pdf") => exports::paper(files, path, read).await,
            (FileKind::Table, "xlsx") => {
                off_thread(move || exports::workbook(&read()?, file_stem(&path))).await
            }
            (FileKind::Slides, "pptx") => {
                let (slides, deck) = off_thread(move || frames(&dir, &path)).await?;
                let deck = deck.unwrap_or_default();
                exports::presentation(files, deck, slides).await
            }
            (FileKind::Slides | FileKind::Canvas, "pdf") => {
                let (frames, _) = off_thread(move || frames(&dir, &path)).await?;
                exports::pdf(files, frames).await.map(Exported::from)
            }
            // A frame or a slide is as large as its canvas has it.
            (_, "pdf" | "png") if let Some(board) = board_root(&path) => {
                let board = board.to_owned();
                let (mut frames, _) = off_thread(move || frames(&dir, &board)).await?;
                frames.retain(|(_, frame)| frame.path == path);
                let (_, frame) = frames.first().cloned().ok_or("It is not in the canvas")?;
                if to == "pdf" {
                    exports::pdf(files, frames).await.map(Exported::from)
                } else {
                    let at = exports::look(Take::Picture);
                    let seen = exports::draw(files, frame, at).await;
                    seen.map(|seen| seen.picture.into())
                }
            }
            (FileKind::Image, "png") => {
                off_thread(move || Ok(svg_as_png(read()?.as_bytes(), &drawings())?.0.into())).await
            }
            (_, "pdf" | "png") if is_page(&path) => {
                let runtime = tokio::runtime::Handle::current();
                let page = PageHost::new(api.clone(), runtime, space, dir, &path).for_bot();
                let text = off_thread(read).await?;
                match to.as_str() {
                    "pdf" => exports::sheet(page, text, WINDOW.0).await,
                    _ => picture(page, text).await,
                }
            }
            _ if local_document::is_document(into) || local_document::is_document(&path) => {
                Err(format!("A .{to} file cannot be made of it here"))
            }
            // One kind of text as another.
            _ => return Ok(None),
        };
        made.map(Some)
    }
}
