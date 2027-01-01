//! What a page of My Space keeps: its `localStorage`, in a JSON file beside it (`plan.html` keeps
//! `plan.data.json`) that people and bots can read and change. The page sees text; a value that
//! is JSON itself is written as JSON.
use super::disk;
use crate::client::ApiClient;
use crate::models::spaces::is_page;
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path};

/// What a page keeps, as it sees it.
pub(in crate::client) type Items = BTreeMap<String, String>;
/// What changed by key: the new text, or `None` for what was removed.
pub(in crate::client) type Changes = BTreeMap<String, Option<String>>;

/// Where the page at `page` keeps its data.
pub fn data_file(page: &str) -> String {
    let stem = page.rsplit_once('.').map_or(page, |(stem, _)| stem);
    format!("{stem}.data.json")
}

/// The object in a data file. One that is anything else is left alone and never written over.
fn object(path: &str, text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("it does not hold a JSON object".to_owned()),
        Err(error) => Err(error.to_string()),
    }
    .map_err(|why| format!("This page can neither load nor save its data in {path}: {why}"))
}

fn seen(value: Value) -> String {
    match value {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

/// `text` as JSON when the page would get back exactly what it gave, else as a string.
fn kept(text: String) -> Value {
    serde_json::from_str::<Value>(&text)
        .ok()
        .filter(|value| !value.is_string() && value.to_string().as_str() == text)
        .unwrap_or(Value::String(text))
}

/// What the page at `page` kept. For a bot's look, only what a bot may read.
pub(in crate::client) fn read(root: &Path, page: &str, for_bot: bool) -> Result<Items, String> {
    let path = data_file(page);
    let text = if for_bot {
        disk::read_for_bot(root, &path)
    } else {
        disk::read(root, &path).and_then(|read| match read.file.content {
            Some(text) if !read.file.truncated => Ok(text),
            _ => Err(format!("{path} is not a text file of at most 1 MiB")),
        })
    };
    let text = match text {
        Err(error) if disk::is_not_found_error(&error) => return Ok(Items::new()),
        text => text?,
    };
    let object = object(&path, &text)?;
    Ok(object.into_iter().map(|(k, v)| (k, seen(v))).collect())
}

/// Puts `changes` into the data file, whatever else it holds by now. A page that is gone keeps
/// nothing any more.
pub(in crate::client) fn write(
    api: &ApiClient,
    space: &str,
    root: &Path,
    page: &str,
    changes: &Changes,
) -> Result<(), String> {
    disk::inspect(root, page)?;
    let path = data_file(page);
    let before = match disk::read(root, &path) {
        Ok(read) => Some(read.file),
        Err(error) if disk::is_not_found_error(&error) => None,
        Err(error) => return Err(error),
    };
    let mut object = match &before {
        Some(file) if file.truncated => return Err(format!("{path} is over 1 MiB")),
        Some(file) => object(&path, file.content.as_deref().unwrap_or("not text"))?,
        None => Map::new(),
    };
    for (key, text) in changes {
        match text {
            Some(text) => object.insert(key.clone(), kept(text.clone())),
            None => object.shift_remove(key),
        };
    }
    let value = Value::Object(object);
    // Laid out for people while it fits, as small as it gets when it does not.
    let text = serde_json::to_string_pretty(&value)
        .ok()
        .map(|text| text + "\n")
        .filter(|text| text.len() as u64 <= disk::MAX_BYTES)
        .unwrap_or_else(|| value.to_string());
    match before {
        Some(file) if file.content.as_deref() == Some(&text) => Ok(()),
        Some(file) => api
            .save_with_aliases(space, root, &path, &text, file.modified_at.as_deref())
            .map(|_| ()),
        None if value.as_object().is_some_and(Map::is_empty) => Ok(()),
        None => disk::create_bytes(root, &path, &text).map(|_| ()),
    }
}

/// A page that is renamed or moved takes its data along.
pub(in crate::client) fn renamed(root: &Path, from: &str, to: &str) {
    if !is_page(from) || !is_page(to) {
        return;
    }
    if let Err(error) = disk::rename(root, &data_file(from), &data_file(to))
        && !disk::is_not_found_error(&error)
    {
        log::warn!("a page's data stays at its old name: {error}");
    }
}

/// A deleted page takes its data to the trash with it.
pub(in crate::client) fn deleted(root: &Path, page: &str) {
    if is_page(page)
        && let Err(error) = disk::trash(root, &data_file(page))
        && !disk::is_not_found_error(&error)
    {
        log::warn!("a deleted page's data stays: {error}");
    }
}
