//! Field readers that keep a bad value from losing its node.
//!
//! An optional field that cannot be read falls back to its default and leaves a note; a
//! scalar where text is wanted is taken as text; numbers may arrive as numeric strings. A
//! required field that cannot be read is an error, which [`crate::parse`] turns into one
//! unavailable node. Notes are collected only while [`record`] runs.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::types::{StateVal, UiAction};

thread_local! {
    static RECORDING: Cell<bool> = const { Cell::new(false) };
    static NOTES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Runs `read` and returns what it gave with the notes left while it ran.
pub(crate) fn record<T>(read: impl FnOnce() -> T) -> (T, Vec<String>) {
    let was = RECORDING.with(|recording| recording.replace(true));
    let out = read();
    RECORDING.with(|recording| recording.set(was));
    let notes = NOTES.with(|notes| std::mem::take(&mut *notes.borrow_mut()));
    (out, notes)
}

fn note(message: String) {
    if RECORDING.with(Cell::get) {
        NOTES.with(|notes| notes.borrow_mut().push(message));
    }
}

/// How a value reads in a note: its JSON, cut short.
fn shown(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(40) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn scalar_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

/// Required text. A number or a boolean is taken as its text.
pub(crate) fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = Value::deserialize(d)?;
    scalar_text(&value)
        .ok_or_else(|| D::Error::custom(format!("expected text, got {}", shown(&value))))
}

/// Optional text.
pub(crate) fn opt_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    let text = scalar_text(&value);
    if text.is_none() {
        note(format!("expected text, got {}; ignored", shown(&value)));
    }
    Ok(text)
}

pub(crate) fn text_or_empty<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    opt_text(d).map(Option::unwrap_or_default)
}

fn text_items(value: Value) -> Option<Vec<String>> {
    let Value::Array(items) = value else {
        return None;
    };
    Some(
        items
            .into_iter()
            .filter_map(|item| {
                let text = scalar_text(&item);
                if text.is_none() {
                    note(format!("expected text, got {}; left out", shown(&item)));
                }
                text
            })
            .collect(),
    )
}

/// A required list of texts.
pub(crate) fn texts<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let value = Value::deserialize(d)?;
    let shown_value = shown(&value);
    text_items(value).ok_or_else(|| D::Error::custom(format!("expected a list, got {shown_value}")))
}

pub(crate) fn texts_or_empty<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(Vec::new());
    }
    let shown_value = shown(&value);
    Ok(text_items(value).unwrap_or_else(|| {
        note(format!("expected a list, got {shown_value}; ignored"));
        Vec::new()
    }))
}

/// A required number. A numeric string is taken as its number.
pub(crate) fn number<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = Value::deserialize(d)?;
    scalar_number(&value)
        .ok_or_else(|| D::Error::custom(format!("expected a number, got {}", shown(&value))))
}

pub(crate) fn opt_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    let number = scalar_number(&value);
    if number.is_none() {
        note(format!("expected a number, got {}; ignored", shown(&value)));
    }
    Ok(number)
}

pub(crate) fn opt_f32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
    opt_f64(d).map(|number| number.map(|n| n as f32))
}

pub(crate) fn opt_usize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    let count = scalar_number(&value)
        .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n <= u32::MAX as f64)
        .map(|n| n as usize);
    if count.is_none() {
        note(format!(
            "expected a whole number, got {}; ignored",
            shown(&value)
        ));
    }
    Ok(count)
}

/// Numbers kept in place: one that cannot be read counts as 0 so the rest stay aligned.
pub(crate) fn numbers<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
    let value = Value::deserialize(d)?;
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => Ok(items
            .iter()
            .map(|item| {
                scalar_number(item).unwrap_or_else(|| {
                    note(format!(
                        "expected a number, got {}; counted as 0",
                        shown(item)
                    ));
                    0.0
                })
            })
            .collect()),
        other => {
            note(format!(
                "expected a list of numbers, got {}; ignored",
                shown(&other)
            ));
            Ok(Vec::new())
        }
    }
}

pub(crate) fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let value = Value::deserialize(d)?;
    let flag = match &value {
        Value::Null => Some(false),
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => number.as_f64().map(|n| n != 0.0),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    };
    Ok(flag.unwrap_or_else(|| {
        note(format!(
            "expected true or false, got {}; ignored",
            shown(&value)
        ));
        false
    }))
}

fn read_choice<T: DeserializeOwned>(value: Value) -> Option<T> {
    if value.is_null() {
        return None;
    }
    let named = match &value {
        Value::String(name) => Value::String(name.trim().to_ascii_lowercase()),
        other => other.clone(),
    };
    match serde_json::from_value(named) {
        Ok(choice) => Some(choice),
        Err(err) => {
            note(format!("{err}; the default is used"));
            None
        }
    }
}

/// One of a fixed set of names (a tone, a style, a chart kind), in any case.
pub(crate) fn choice<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    Ok(read_choice(Value::deserialize(d)?).unwrap_or_default())
}

pub(crate) fn opt_choice<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(read_choice(Value::deserialize(d)?))
}

/// A button's action: text to send, or a mapping with one of `send`, `copy` or `open`.
pub(crate) fn action<'de, D: Deserializer<'de>>(d: D) -> Result<UiAction, D::Error> {
    let value = Value::deserialize(d)?;
    if let Some(text) = scalar_text(&value) {
        return Ok(UiAction::Send(text));
    }
    let Value::Object(entries) = &value else {
        return Err(D::Error::custom(format!(
            "expected text or one of send, copy or open, got {}",
            shown(&value)
        )));
    };
    let mut named = entries.iter().filter_map(|(key, text)| {
        let make: fn(String) -> UiAction = match key.trim().to_ascii_lowercase().as_str() {
            "send" => UiAction::Send,
            "copy" => UiAction::Copy,
            "open" => UiAction::Open,
            _ => return None,
        };
        Some((key, make, text))
    });
    let (key, make, text) = named.next().ok_or_else(|| {
        D::Error::custom(format!(
            "an action names one of send, copy or open, got {}",
            shown(&value)
        ))
    })?;
    if named.next().is_some() {
        return Err(D::Error::custom(
            "an action names only one of send, copy or open",
        ));
    }
    if entries.len() > 1 {
        note(format!(
            "an action takes only `{key}`; the other keys are ignored"
        ));
    }
    let text = scalar_text(text).ok_or_else(|| {
        D::Error::custom(format!("expected text for `{key}`, got {}", shown(text)))
    })?;
    Ok(make(text))
}

/// Table rows; a row that is not a list is left out.
pub(crate) fn rows<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<Value>>, D::Error> {
    let value = Value::deserialize(d)?;
    let Value::Array(rows) = value else {
        return Err(D::Error::custom(format!(
            "expected a list of rows, got {}",
            shown(&value)
        )));
    };
    Ok(rows
        .into_iter()
        .filter_map(|row| match row {
            Value::Array(cells) => Some(cells),
            other => {
                note(format!(
                    "a row must be a list, got {}; left out",
                    shown(&other)
                ));
                None
            }
        })
        .collect())
}

/// Starting values: text, numbers and booleans; anything else is left out.
pub(crate) fn state<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, StateVal>, D::Error> {
    let value = Value::deserialize(d)?;
    let Value::Object(entries) = value else {
        if !value.is_null() {
            note(format!(
                "`state` must be a mapping, got {}; ignored",
                shown(&value)
            ));
        }
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(key, value)| {
            let start = match &value {
                Value::Bool(flag) => Some(StateVal::Bool(*flag)),
                Value::Number(number) => number.as_f64().map(StateVal::Number),
                Value::String(text) => Some(StateVal::String(text.clone())),
                _ => None,
            };
            if start.is_none() {
                note(format!(
                    "state `{key}` must be text, a number or true/false, got {}; left out",
                    shown(&value)
                ));
            }
            start.map(|start| (key, start))
        })
        .collect())
}
