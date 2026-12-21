//! The rows a table or chart reads from a Space file: a `.csv` file with a header row, or a
//! `.json` list of records.

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::types::ChartSeriesSpec;

/// The most rows read from a file; the rest are counted, not kept.
pub const MAX_ROWS: usize = 1000;
/// The most columns read from a file.
pub const MAX_COLUMNS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFormat {
    Csv,
    Json,
}

/// The format a data file's name says it holds.
pub fn format_of(path: &str) -> Option<DataFormat> {
    let (_, extension) = path.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "csv" => Some(DataFormat::Csv),
        "json" => Some(DataFormat::Json),
        _ => None,
    }
}

/// A file's rows, every cell as text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Rows past [`MAX_ROWS`], left out.
    pub dropped_rows: usize,
}

/// What a chart draws from a file.
#[derive(Debug, Clone)]
pub struct ChartData {
    pub labels: Vec<String>,
    pub series: Vec<ChartSeriesSpec>,
}

/// Reads a data file's text by the format its name says.
pub fn read(path: &str, text: &str) -> Result<DataTable, String> {
    let table = match format_of(path) {
        Some(DataFormat::Csv) => read_csv(text)?,
        Some(DataFormat::Json) => read_json(text)?,
        None => return Err("is not a .csv or .json file".to_owned()),
    };
    if table.columns.is_empty() {
        return Err("has no columns".to_owned());
    }
    Ok(table)
}

/// A cell's number: plain digits, with an optional sign, thousands commas, a leading currency
/// sign or a trailing `%`.
pub fn number(cell: &str) -> Option<f64> {
    let text = cell.trim();
    let text = text.strip_prefix(['$', '€', '£', '¥']).unwrap_or(text);
    let text = text.strip_suffix('%').unwrap_or(text).trim();
    text.parse::<f64>()
        .ok()
        .or_else(|| text.replace(',', "").parse::<f64>().ok())
        .filter(|number| number.is_finite())
}

impl DataTable {
    /// A column by its name, matched exactly and then ignoring case and spaces around it.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name).or_else(|| {
            let wanted = name.trim();
            self.columns
                .iter()
                .position(|c| c.trim().eq_ignore_ascii_case(wanted))
        })
    }

    /// The table with only the named columns, in that order; all of them when none are named.
    pub fn pick(&self, names: &[String]) -> Result<Self, String> {
        if names.is_empty() {
            return Ok(self.clone());
        }
        let picked: Vec<usize> = names
            .iter()
            .map(|name| self.column(name).ok_or_else(|| missing(name)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            columns: picked.iter().map(|&i| self.columns[i].clone()).collect(),
            rows: self
                .rows
                .iter()
                .map(|row| picked.iter().map(|&i| row[i].clone()).collect())
                .collect(),
            dropped_rows: self.dropped_rows,
        })
    }

    /// Labels from column `x` (the first column when `None`) and one series per named
    /// column; every number column but the labels when no series are named.
    pub fn chart(&self, x: Option<&str>, series: &[ChartSeriesSpec]) -> Result<ChartData, String> {
        let x_index = match x {
            Some(name) => self.column(name).ok_or_else(|| missing(name))?,
            None => 0,
        };
        let labels = self.rows.iter().map(|row| row[x_index].clone()).collect();
        let series = if series.is_empty() {
            let drawn: Vec<ChartSeriesSpec> = (0..self.columns.len())
                .filter(|&i| i != x_index && self.numeric(i))
                .map(|i| ChartSeriesSpec {
                    name: self.columns[i].clone(),
                    values: self.numbers(i),
                    exprs: Vec::new(),
                    column: Some(self.columns[i].clone()),
                    tone: None,
                })
                .collect();
            if drawn.is_empty() {
                return Err("has no columns of numbers to draw".to_owned());
            }
            drawn
        } else {
            series
                .iter()
                .map(|spec| {
                    let name = spec.column.as_deref().unwrap_or(&spec.name);
                    let index = self.column(name).ok_or_else(|| missing(name))?;
                    Ok(ChartSeriesSpec {
                        name: if spec.name.trim().is_empty() {
                            self.columns[index].clone()
                        } else {
                            spec.name.clone()
                        },
                        values: self.numbers(index),
                        exprs: Vec::new(),
                        column: Some(self.columns[index].clone()),
                        tone: spec.tone,
                    })
                })
                .collect::<Result<_, String>>()?
        };
        Ok(ChartData { labels, series })
    }

    /// A column's numbers; a cell that is not a number counts as 0 so points stay aligned.
    fn numbers(&self, index: usize) -> Vec<f64> {
        self.rows
            .iter()
            .map(|row| number(&row[index]).unwrap_or(0.0))
            .collect()
    }

    /// Whether every filled cell of a column is a number, and at least one is.
    fn numeric(&self, index: usize) -> bool {
        let mut filled = self
            .rows
            .iter()
            .map(|row| row[index].trim())
            .filter(|cell| !cell.is_empty())
            .peekable();
        filled.peek().is_some() && filled.all(|cell| number(cell).is_some())
    }
}

fn missing(name: &str) -> String {
    format!("has no column `{name}`")
}

/// Builds the table from a header and records, padding short rows and cutting long ones.
fn table(header: Vec<String>, records: impl Iterator<Item = Vec<String>>) -> DataTable {
    let columns: Vec<String> = header
        .into_iter()
        .take(MAX_COLUMNS)
        .enumerate()
        .map(|(index, name)| {
            let name = name.trim();
            if name.is_empty() {
                format!("Column {}", index + 1)
            } else {
                name.to_owned()
            }
        })
        .collect();
    let mut rows = Vec::new();
    let mut dropped_rows = 0;
    for mut record in records {
        if rows.len() == MAX_ROWS {
            dropped_rows += 1;
            continue;
        }
        record.resize(columns.len(), String::new());
        rows.push(record);
    }
    DataTable {
        columns,
        rows,
        dropped_rows,
    }
}

/// CSV with a header row. Fields may be quoted (`"a, b"`, `""` for a quote); a file whose
/// header has no comma but has semicolons or tabs is read with those.
fn read_csv(text: &str) -> Result<DataTable, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first_line = text.lines().next().unwrap_or("");
    let delimiter = [',', ';', '\t']
        .into_iter()
        .max_by_key(|d| (first_line.matches(*d).count(), *d == ','))
        .unwrap_or(',');
    let mut records = csv_records(text, delimiter)?.into_iter();
    let header = records.next().ok_or_else(|| "is empty".to_owned())?;
    Ok(table(header, records))
}

fn csv_records(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, String> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut end_record = |record: &mut Vec<String>, field: &mut String| {
        record.push(std::mem::take(field));
        let done = std::mem::take(record);
        // A blank line is no record.
        if !(done.len() == 1 && done[0].trim().is_empty()) {
            records.push(done);
        }
    };
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if field.trim().is_empty() => {
                field.clear();
                quoted = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => end_record(&mut record, &mut field),
            ch if ch == delimiter => record.push(std::mem::take(&mut field)),
            ch => field.push(ch),
        }
    }
    if quoted {
        return Err("has a quoted field that is never closed".to_owned());
    }
    if !field.is_empty() || !record.is_empty() {
        end_record(&mut record, &mut field);
    }
    Ok(records)
}

/// JSON: a list of records (`[{"month": "Jan", "sales": 12}, …]`), a list of rows whose
/// first row is the header, or a mapping that holds one such list (`{"rows": […]}`).
fn read_json(text: &str) -> Result<DataTable, String> {
    let json: Json =
        serde_json::from_str(text).map_err(|err| format!("is not valid JSON ({err})"))?;
    let items = match json {
        Json::List(items) => items,
        Json::Map(entries) => {
            let mut lists: Vec<(String, Vec<Json>)> = entries
                .into_iter()
                .filter_map(|(key, value)| match value {
                    Json::List(items) => Some((key, items)),
                    _ => None,
                })
                .collect();
            match lists.len() {
                0 => return Err("holds no list of rows".to_owned()),
                1 => lists.remove(0).1,
                _ => lists
                    .into_iter()
                    .find(|(key, _)| key == "rows")
                    .map(|(_, items)| items)
                    .ok_or_else(|| "holds more than one list and none is `rows`".to_owned())?,
            }
        }
        Json::Scalar(_) => return Err("holds no list of rows".to_owned()),
    };
    match items.first() {
        None => Err("has no rows".to_owned()),
        Some(Json::Map(_)) => {
            let mut header: Vec<String> = Vec::new();
            for item in &items {
                if let Json::Map(entries) = item {
                    for (key, _) in entries {
                        if !header.contains(key) {
                            header.push(key.clone());
                        }
                    }
                }
            }
            header.truncate(MAX_COLUMNS);
            let records = items.into_iter().map(|item| match item {
                Json::Map(entries) => header
                    .iter()
                    .map(|column| {
                        entries
                            .iter()
                            .find(|(key, _)| key == column)
                            .map(|(_, value)| value.cell())
                            .unwrap_or_default()
                    })
                    .collect(),
                other => vec![other.cell()],
            });
            Ok(table(header.clone(), records))
        }
        Some(Json::List(_)) => {
            let mut records = items.into_iter().map(|item| match item {
                Json::List(cells) => cells.iter().map(Json::cell).collect(),
                other => vec![other.cell()],
            });
            let header = records.next().unwrap_or_default();
            Ok(table(header, records))
        }
        Some(Json::Scalar(_)) => Ok(table(
            vec!["value".to_owned()],
            items.iter().map(|item| vec![item.cell()]),
        )),
    }
}

/// JSON that keeps a mapping's keys in the file's order, so columns read left to right.
enum Json {
    Scalar(serde_json::Value),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    fn cell(&self) -> String {
        match self {
            Self::Scalar(serde_json::Value::String(text)) => text.clone(),
            Self::Scalar(serde_json::Value::Null) => String::new(),
            Self::Scalar(other) => other.to_string(),
            Self::List(items) => format!(
                "[{}]",
                items.iter().map(Json::cell).collect::<Vec<_>>().join(", ")
            ),
            Self::Map(entries) => format!(
                "{{{}}}",
                entries
                    .iter()
                    .map(|(key, value)| format!("{key}: {}", value.cell()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Scalar(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Json, E> {
        Ok(Json::Scalar(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Scalar(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Json, E> {
        Ok(Json::Scalar(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Json, E> {
        Ok(Json::Scalar(value.into()))
    }

    fn visit_string<E>(self, value: String) -> Result<Json, E> {
        Ok(Json::Scalar(value.into()))
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Scalar(serde_json::Value::Null))
    }

    fn visit_none<E>(self) -> Result<Json, E> {
        Ok(Json::Scalar(serde_json::Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Json::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = map.next_entry::<String, Json>()? {
            entries.push(entry);
        }
        Ok(Json::Map(entries))
    }
}
