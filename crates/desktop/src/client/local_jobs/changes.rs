//! What bots change in My Space: files they write or edit, and files and folders they move, copy
//! or delete. Each change is made once, however often its job is claimed.
use rushdino_documents::{DocumentKind, workbook};

use super::*;
use crate::client::PageFiles;
use crate::exports::{self, Exported};
use crate::models::sheet;
use crate::models::spaces::{file_stem, is_office};
use local_versions::sections::{Outcome, Record};

/// The most a document may say for its text to be changed.
const MAX_DOCUMENT_TEXT: usize = 8 * 1024 * 1024;
const NO_TEXT: &str = "Text is not written over a PDF or an Office file";
const IS_OPEN: &str = "The file looks open in Word, Excel or PowerPoint, which does not show this \
    change and writes over it at the next save there: the operator has to close it without saving";

/// Where a change is made.
#[derive(Clone, Copy)]
pub(super) struct Place<'a> {
    pub api: &'a ApiClient,
    pub space: &'a str,
    pub root: &'a Path,
    pub receipt: &'a Path,
    pub conflict: Option<&'a Mutex<Option<Value>>>,
    pub authorize: Option<&'a dyn Fn() -> Result<(), String>>,
}

impl Place<'_> {
    fn authorize_write(self) -> Result<(), String> {
        if let Some(authorize) = self.authorize {
            authorize()?;
        }
        Ok(())
    }
}

/// A change that is in: where the result is, and what the bot should know of it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Done {
    pub path: String,
    pub notes: Vec<String>,
}

/// What a file gets to hold.
struct Made {
    bytes: Vec<u8>,
    notes: Vec<String>,
}

impl From<Exported> for Made {
    fn from(exported: Exported) -> Self {
        Self {
            bytes: exported.bytes,
            notes: exported.note.into_iter().collect(),
        }
    }
}

/// What was about to be done, for the job that comes again because its answer was lost.
#[derive(Serialize, Deserialize)]
struct Receipt {
    change: String,
    path: String,
    /// The digest of what the file was about to hold, or the identity of what was about to go.
    of: String,
    #[serde(default)]
    output: Option<(String, u64, String)>,
    notes: Vec<String>,
}

/// Draws the pictures of a Word file that are drawings.
pub(super) fn drawings() -> gpui::SvgRenderer {
    gpui::SvgRenderer::new(Arc::new(crate::assets::RushAssets))
}

fn text_of(bytes: &[u8]) -> Result<&str, String> {
    let text = std::str::from_utf8(bytes).ok();
    text.filter(|text| !text.contains('\0'))
        .ok_or_else(|| "Not a UTF-8 text file".to_owned())
}

/// Whether an Office app has the file open: it then keeps a file beside it, named after it but for
/// the first letters, which make room for the mark in Word.
fn is_open_in_office(root: &Path, path: &str) -> bool {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let cut = |letters: usize| name.char_indices().nth(letters).map(|(at, _)| &name[at..]);
    let mut marks = (0..=2).filter_map(cut).map(|name| format!("~${name}"));
    is_office(path) && marks.any(|mark| root.join(folder).join(mark).exists())
}

/// Works out a table of formulas for the workbook they are of.
fn worked_out(table: &str) -> Option<HashMap<(u32, u32), workbook::Given>> {
    use sheet::{Value, formula::Fault};
    use workbook::Given;
    let (_, results) = sheet::given::worked_out(table, sheet::READ_AT_MOST)?;
    // What fills several cells or cannot be laid out here is left to Excel, where a formula of a
    // workbook has the cells it was given.
    let is_known = |(place, value): &(sheet::Place, &Value)| {
        !matches!(value, Value::Fault(Fault::Spill | Fault::Empty))
            && results.filled(*place).is_none()
    };
    let given = results.iter().filter(is_known).map(|(place, value)| {
        let given = match value {
            Value::Nothing => Given::Number(0.0),
            Value::Number(number) => Given::Number(number.value),
            Value::Text(text) => Given::Text(text.to_string()),
            Value::Bool(yes) => Given::Bool(*yes),
            Value::Fault(fault) => Given::Fault(fault.sign().to_owned()),
        };
        ((place.row as u32 + 1, place.col as u32 + 1), given)
    });
    Some(given.collect())
}

impl Job {
    /// Where a move or a copy goes.
    pub(super) fn goes_to(&self) -> Option<&str> {
        self.request.as_ref()?.into.as_deref()
    }

    /// Whether the job is about an entry as a whole, not about what it holds.
    pub(super) fn arranges(&self) -> bool {
        matches!(self.local_id.as_str(), "move" | "copy" | "trash")
    }

    /// Makes, changes, moves, copies or deletes the file. A copy that is another kind of file was
    /// `made` before.
    pub(super) fn change_once(
        &self,
        place: Place<'_>,
        made: Option<Exported>,
    ) -> Result<Done, String> {
        const MISSING: &str = "What to save did not arrive";
        let is_document = local_document::is_document(&self.path);
        let is_project = self.path.to_ascii_lowercase().ends_with(".rdvideo");
        match self.local_id.split(':').next().unwrap_or_default() {
            "move" | "copy" | "trash" => self.arrange_once(place, made),
            "cut" => {
                if !is_project
                    || self.cut.is_none()
                    || self.size != 0
                    || !self.modified_at.is_empty()
                {
                    return Err("Expected a new .rdvideo project".into());
                }
                if let Some(done) = self.is_in(place, &local_disk::whole(place.root, &self.path)) {
                    return Ok(done);
                }
                self.put(place, None, made.ok_or(MISSING)?.into())
            }
            "retouch" => {
                let ask = self.retouch.clone().ok_or(MISSING)?;
                self.edit_text_once(place, |text| local_video::retouched(text, ask))
            }
            "write" | "edit" if is_project => {
                Err("Video projects change only through their editor".into())
            }
            "write" => self.write_once(place, self.write.as_ref().ok_or(MISSING)?),
            "edit" if FileKind::from_name(&self.path) == FileKind::Doc => {
                self.patch_once(place, self.edit.as_ref().ok_or(MISSING)?)
            }
            "edit" => {
                let edits = &self.edit.as_ref().ok_or(MISSING)?.edits;
                let change = |text: &str, most: usize| {
                    apply_edits(text, edits, most).map(|(after, _)| after)
                };
                match DocumentKind::from_name(&self.path) {
                    Some(kind @ (DocumentKind::Docx | DocumentKind::Pptx)) => {
                        self.edit_once(place, |file| {
                            let bytes = rushdino_documents::rewrite(kind, file, |text| {
                                change(text, MAX_DOCUMENT_TEXT)
                            })?;
                            Ok(Exported::from(bytes).into())
                        })
                    }
                    _ if is_document => Err(NO_TEXT.into()),
                    _ => {
                        let most = local_disk::most_bytes(&self.path) as usize;
                        self.edit_text_once(place, |text| change(text, most))
                    }
                }
            }
            "cells" => {
                let cells = self.cells.as_ref().ok_or(MISSING)?.cells.iter();
                let cells: Vec<_> = cells
                    .map(|edit| (edit.cell.clone(), edit.value.clone()))
                    .collect();
                self.edit_once(place, |file| {
                    let changed = workbook::set_cells(file, &cells, &worked_out)?;
                    Ok(Made {
                        bytes: changed.file,
                        notes: changed.notes,
                    })
                })
            }
            _ if is_document && self.local_id != "folder" => Err(NO_TEXT.into()),
            _ => place
                .authorize_write()
                .and_then(|()| {
                    let parent = self.write_parent(place)?;
                    self.create_under(
                        place.root,
                        place.receipt,
                        parent.as_ref().map(|(folder, id)| (*folder, id.as_str())),
                    )
                })
                .map(|path| Done {
                    path,
                    notes: Vec::new(),
                }),
        }
    }

    pub(super) fn is_new_write(&self) -> bool {
        self.local_id.starts_with("write:")
            && self.write.as_ref().is_some_and(|w| w.revision.is_none())
    }

    pub(super) fn write_parent(&self, place: Place<'_>) -> Result<Option<(&str, String)>, String> {
        let Some(expected) = &self.parent_local_id else {
            return Ok(None);
        };
        let parent = board_root(&self.path)
            .filter(|root| *root != self.path)
            .or_else(|| self.path.rsplit_once('/').map(|(folder, _)| folder))
            .ok_or("Missing destination folder")?;
        let (raw, _, _, is_file) = local_disk::inspect_created(place.root, parent)?;
        if is_file
            || place
                .api
                .stable_id(place.space, &raw)
                .map_err(|e| e.message)?
                != *expected
        {
            return Err("The destination folder changed".into());
        }
        Ok(Some((parent, raw)))
    }

    pub(super) fn confirm_write(&self, place: Place<'_>) -> Result<Option<Value>, String> {
        self.write_parent(place)?;
        let output = self
            .receipt(place)
            .and_then(|r| r.output)
            .ok_or("Missing write receipt")?;
        if local_disk::inspect(place.root, &self.path)? != output {
            return Err("The saved file changed before confirmation".into());
        }
        Ok((!local_spaces::is_canvas_child(&self.path)).then(|| {
            entry_metadata(
                place.api,
                place.space,
                &self.path,
                output.0,
                output.1,
                output.2,
                true,
            )
        }))
    }

    pub(super) fn write_once(&self, place: Place<'_>, write: &TextWrite) -> Result<Done, String> {
        if write.revision.is_some() && FileKind::from_name(&self.path) == FileKind::Doc {
            return Err("Read the Markdown sections and edit one section at a time".into());
        }
        if write.content.len() as u64 > local_disk::most_bytes(&self.path) {
            return Err("The text is too long".into());
        }
        let now = local_disk::whole(place.root, &self.path);
        if let Some(done) = self.is_in(place, &now) {
            if self.is_new_write() {
                self.confirm_write(place)?;
            }
            return Ok(done);
        }
        let ending = self.path.rsplit('.').next().unwrap_or_default();
        let made = match ending.to_ascii_lowercase().as_str() {
            "docx" => {
                let files = PageFiles::new(place.root.to_owned(), "");
                exports::word(&files, &self.path, &write.content, &drawings())?
            }
            "xlsx" => exports::workbook(&write.content, file_stem(&self.path))?,
            _ if local_document::is_document(&self.path) => return Err(NO_TEXT.into()),
            _ => write.content.clone().into_bytes().into(),
        };
        self.put(place, write.revision.as_deref(), made.into())
    }

    fn patch_once(&self, place: Place<'_>, edit: &TextEdits) -> Result<Done, String> {
        let path = &self.path;
        let before = local_disk::inspect(place.root, path)?;
        let file_id = place
            .api
            .stable_id(place.space, &before.0)
            .map_err(|e| e.message)?;
        if edit.section.file_id != file_id {
            return Err("Conflict: the Markdown file was replaced. Read it again.".into());
        }
        let text = local_disk::read_for_bot(place.root, path)?;
        if before != local_disk::inspect(place.root, path)? {
            return Err("Conflict: the file changed while reading".into());
        }
        if let Some(done) = self.is_in(place, &Ok((text.as_bytes().to_vec(), before.2.clone()))) {
            return Ok(done);
        }
        match edit
            .section
            .apply(place.root, path, &text, &before.2, &edit.edits, &self.id)?
        {
            Outcome::Conflict(info) => {
                if let Some(details) = place.conflict {
                    *details.lock().map_err(|_| "Conflict details unavailable")? = Some(info);
                }
                Err("Conflict: the section or a related section changed. Read it again.".into())
            }
            Outcome::AlreadyApplied => {
                self.save_receipt(place, sha256_hex(text.as_bytes()), &[])?;
                Ok(Done {
                    path: path.clone(),
                    notes: Vec::new(),
                })
            }
            Outcome::Save(after, record) => self.put_patch(
                place,
                Some(&before.2),
                Exported::from(after.into_bytes()).into(),
                Some(record),
            ),
        }
    }

    fn edit_text_once(
        &self,
        place: Place<'_>,
        change: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<Done, String> {
        self.edit_once(place, |file| {
            let after = change(text_of(file)?)?;
            Ok(Exported::from(after.into_bytes()).into())
        })
    }

    /// Changes the file as it is now.
    fn edit_once(
        &self,
        place: Place<'_>,
        change: impl FnOnce(&[u8]) -> Result<Made, String>,
    ) -> Result<Done, String> {
        let now = local_disk::whole(place.root, &self.path);
        if let Some(done) = self.is_in(place, &now) {
            return Ok(done);
        }
        let (file, revision) = now?;
        let mut made = change(&file)?;
        if is_open_in_office(place.root, &self.path) {
            made.notes.push(IS_OPEN.into());
        }
        self.put(place, Some(&revision), made)
    }

    /// The receipt of this job for this path, unless it is another's.
    fn receipt(&self, place: Place<'_>) -> Option<Receipt> {
        let saved = std::fs::read(place.receipt).ok()?;
        let receipt: Receipt = serde_json::from_slice(&saved).ok()?;
        (receipt.change == self.local_id && receipt.path == self.path).then_some(receipt)
    }

    fn save_receipt(&self, place: Place<'_>, of: String, notes: &[String]) -> Result<(), String> {
        let receipt = Receipt {
            change: self.local_id.clone(),
            path: self.path.clone(),
            of,
            output: None,
            notes: notes.to_vec(),
        };
        local_spaces::save(place.receipt, &receipt).map_err(|error| error.message)
    }

    /// The change when the file holds it already, whatever the change looks for.
    fn is_in(&self, place: Place<'_>, now: &Result<(Vec<u8>, String), String>) -> Option<Done> {
        let (file, _) = now.as_ref().ok()?;
        let receipt = self.receipt(place)?;
        (receipt.of == sha256_hex(file)).then_some(Done {
            path: receipt.path,
            notes: receipt.notes,
        })
    }

    /// Saves the file, which still has to have this `revision`, or not to be there without one.
    fn put(&self, place: Place<'_>, revision: Option<&str>, made: Made) -> Result<Done, String> {
        self.put_patch(place, revision, made, None)
    }

    fn put_patch(
        &self,
        place: Place<'_>,
        revision: Option<&str>,
        made: Made,
        patch: Option<Record>,
    ) -> Result<Done, String> {
        let Made { bytes, notes } = made;
        // A digest-only intent cannot prove which file was created after a crash.
        if !self.is_new_write() {
            self.save_receipt(place, sha256_hex(&bytes), &notes)?;
        }
        let (root, path) = (place.root, self.path.as_str());
        let by = SavedBy::Bot(self.actor.clone());
        let created = local_versions::keeping_patch(root, path, &bytes, by, patch, || {
            place.authorize_write()?;
            if FileKind::from_name(path) == FileKind::Doc
                && place.api.has_markdown_draft(place.space, path)
            {
                return Err(
                    "Conflict: the editor has unsaved changes. Wait for the user to save.".into(),
                );
            }
            if let Some(edit) = &self.edit
                && FileKind::from_name(path) == FileKind::Doc
            {
                let raw = local_disk::identity(root, path)?;
                if place
                    .api
                    .stable_id(place.space, &raw)
                    .map_err(|e| e.message)?
                    != edit.section.file_id
                {
                    return Err("Conflict: the Markdown file was replaced".into());
                }
            }
            match revision {
                Some(_) => place
                    .api
                    .save_with_aliases(place.space, root, path, &bytes, revision)
                    .map(|_| None),
                None => {
                    let parent = self.write_parent(place)?;
                    let (raw, entry) = local_disk::create_bytes_identified(
                        root,
                        path,
                        &bytes,
                        parent.as_ref().map(|(folder, id)| (*folder, id.as_str())),
                    )?;
                    Ok(Some((
                        raw,
                        entry.size.ok_or("Missing saved size")?,
                        entry.modified_at.ok_or("Missing saved revision")?,
                    )))
                }
            }
        })
        .inspect_err(|_| {
            let _ = std::fs::remove_file(place.receipt);
        })?;
        if self.is_new_write() {
            let receipt = Receipt {
                change: self.local_id.clone(),
                path: self.path.clone(),
                of: sha256_hex(&bytes),
                output: created,
                notes: notes.clone(),
            };
            local_spaces::save(place.receipt, &receipt).map_err(|e| e.message)?;
            self.confirm_write(place)?;
        }
        Ok(Done {
            path: self.path.clone(),
            notes,
        })
    }

    /// Moves, copies or deletes what is at the path.
    fn arrange_once(&self, place: Place<'_>, made: Option<Exported>) -> Result<Done, String> {
        let root = place.root;
        let identity = |path: &str| local_disk::identity(root, path).ok();
        let is_trash = self.local_id == "trash";
        let into = match self.goes_to() {
            Some(into) if !is_trash => into,
            None if is_trash => self.path.as_str(),
            _ => return Err("Where it goes did not arrive".into()),
        };
        if let Some(Receipt { of, notes, .. }) = self.receipt(place) {
            let is_done = match self.local_id.as_str() {
                "trash" => identity(&self.path) != Some(of),
                "move" => identity(into) == Some(of),
                _ => identity(into).is_some(),
            };
            if is_done {
                let path = into.to_owned();
                return Ok(Done { path, notes });
            }
        }
        let made = made.map(Made::from);
        let notes = made
            .as_ref()
            .map_or_else(Vec::new, |made| made.notes.clone());
        place.authorize_write()?;
        self.save_receipt(place, local_disk::identity(root, &self.path)?, &notes)?;
        match (self.local_id.as_str(), made) {
            ("trash", _) => local_spaces::trash_entry(root, &self.path),
            ("move", _) => local_spaces::rename_entry(root, &self.path, into).map(drop),
            (_, Some(made)) => local_disk::create_bytes(root, into, made.bytes).map(drop),
            (_, None) => local_disk::copy(root, &self.path, into),
        }
        .inspect_err(|_| {
            let _ = std::fs::remove_file(place.receipt);
        })?;
        let path = into.to_owned();
        Ok(Done { path, notes })
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
