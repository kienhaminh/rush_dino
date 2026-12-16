use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::{Map, Value};

use crate::fonts::mono_font;
use crate::theme::{RADIUS_SM, RushTheme, TYPE_MICRO, TagTone, TypeScale as _, action_icon, tag};

use super::{card_header, card_shell, render_mono_source};

const MAX_TABLE_COLUMNS: usize = 12;
const MAX_TREE_DEPTH: usize = 6;
const MAX_ARRAY_ITEMS: usize = 80;

#[derive(Debug, Clone, PartialEq)]
pub enum StructuredData {
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Tree(Value),
}

pub fn parse_structured_data(format: &str, raw: &str) -> Option<StructuredData> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match format.to_ascii_lowercase().as_str() {
        "csv" => parse_delimited_table(trimmed, ','),
        "tsv" => parse_delimited_table(trimmed, '\t'),
        "json" => serde_json::from_str::<Value>(trimmed)
            .ok()
            .map(classify_value),
        "yaml" | "yml" => serde_yaml::from_str::<Value>(trimmed)
            .ok()
            .map(classify_value),
        "toml" => toml::from_str::<Value>(trimmed).ok().map(classify_value),
        _ => None,
    }
}

fn classify_value(value: Value) -> StructuredData {
    if let Some((headers, rows)) = try_objects_to_table(&value) {
        return StructuredData::Table { headers, rows };
    }
    StructuredData::Tree(value)
}

fn try_objects_to_table(value: &Value) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let arr = value.as_array()?;
    if arr.is_empty() || !arr.iter().all(Value::is_object) {
        return None;
    }
    let mut headers = Vec::new();
    for item in arr {
        let obj = item.as_object()?;
        for key in obj.keys() {
            if !headers.contains(key) {
                headers.push(key.clone());
                if headers.len() > MAX_TABLE_COLUMNS {
                    return None;
                }
            }
        }
    }
    if headers.is_empty() {
        return None;
    }
    let rows = arr
        .iter()
        .map(|item| {
            let obj = item.as_object().expect("checked above");
            headers
                .iter()
                .map(|h| obj.get(h).map(format_scalar_compact).unwrap_or_default())
                .collect()
        })
        .collect();
    Some((headers, rows))
}

fn parse_delimited_table(raw: &str, delimiter: char) -> Option<StructuredData> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut chars = raw.chars().peekable();
    let mut in_quotes = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current_cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current_cell.push(ch);
            }
            continue;
        }
        if ch == '"' && current_cell.is_empty() {
            in_quotes = true;
        } else if ch == delimiter {
            current_row.push(current_cell.trim().to_owned());
            current_cell.clear();
        } else if ch == '\n' {
            current_row.push(current_cell.trim().to_owned());
            current_cell.clear();
            if current_row.iter().any(|c| !c.is_empty()) {
                rows.push(std::mem::take(&mut current_row));
            } else {
                current_row.clear();
            }
        } else if ch != '\r' {
            current_cell.push(ch);
        }
    }
    if !current_cell.is_empty() || !current_row.is_empty() {
        current_row.push(current_cell.trim().to_owned());
        if current_row.iter().any(|c| !c.is_empty()) {
            rows.push(current_row);
        }
    }

    if rows.is_empty() {
        return None;
    }
    let headers = rows.remove(0);
    let col_count = headers.len();
    if col_count == 0 {
        return None;
    }
    let normalized_rows = rows
        .into_iter()
        .map(|mut row| {
            row.resize(col_count, String::new());
            row
        })
        .collect();
    Some(StructuredData::Table {
        headers,
        rows: normalized_rows,
    })
}

fn format_scalar_compact(val: &Value) -> String {
    match val {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(arr) => format!("[{} items]", arr.len()),
        Value::Object(obj) => format!("{{{} keys}}", obj.len()),
    }
}

pub fn render_data_card(
    element_id: SharedString,
    format: String,
    raw: String,
    rush: RushTheme,
) -> AnyElement {
    DataCardBubble {
        element_id,
        format,
        raw,
        rush,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct DataCardBubble {
    element_id: SharedString,
    format: String,
    raw: String,
    rush: RushTheme,
}

impl RenderOnce for DataCardBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let parsed = parse_structured_data(&self.format, &self.raw);
        let raw_toggle = window.use_keyed_state(
            (gpui::ElementId::from(self.element_id.clone()), "data-raw"),
            cx,
            |_, _| false,
        );
        let show_raw = *raw_toggle.read(cx);
        let toggle_handle = raw_toggle.clone();

        let format_upper = self.format.to_ascii_uppercase();
        let (title, badge, icon) = match &parsed {
            Some(StructuredData::Table { headers, rows }) => (
                format!(
                    "{} · {} rows · {} cols",
                    format_upper,
                    rows.len(),
                    headers.len()
                ),
                Some(format_upper.as_str()),
                KitIcon::Table2,
            ),
            Some(StructuredData::Tree(Value::Object(map))) => (
                format!("{} · {} fields", format_upper, map.len()),
                Some(format_upper.as_str()),
                KitIcon::Braces,
            ),
            Some(StructuredData::Tree(Value::Array(arr))) => (
                format!("{} · {} items", format_upper, arr.len()),
                Some(format_upper.as_str()),
                KitIcon::ListFilter,
            ),
            Some(StructuredData::Tree(_)) | None => {
                (format!("{format_upper} data"), None, KitIcon::FileText)
            }
        };

        let header = card_header(icon, title, badge, self.rush).when(parsed.is_some(), |hdr| {
            hdr.child(
                action_icon(
                    SharedString::from(format!("{}-data-toggle", self.element_id)),
                    if show_raw {
                        KitIcon::Eye
                    } else {
                        KitIcon::Code
                    },
                    if show_raw {
                        "Structured view"
                    } else {
                        "Raw source"
                    },
                )
                .on_click(move |_, _, cx| {
                    toggle_handle.update(cx, |flag, cx| {
                        *flag = !*flag;
                        cx.notify();
                    });
                }),
            )
        });

        let body = if !show_raw && let Some(structured) = parsed {
            match structured {
                StructuredData::Table { headers, rows } => {
                    render_structured_table(&self.element_id, headers, rows, self.rush)
                }
                StructuredData::Tree(value) => render_structured_tree(&value, 0, self.rush),
            }
        } else {
            let formatted_raw = if self.format.eq_ignore_ascii_case("json") {
                serde_json::from_str::<Value>(&self.raw)
                    .ok()
                    .and_then(|v| serde_json::to_string_pretty(&v).ok())
                    .unwrap_or_else(|| self.raw.clone())
            } else {
                self.raw.clone()
            };
            render_mono_source(
                SharedString::from(format!("{}-data-raw", self.element_id)),
                &formatted_raw,
                self.rush,
            )
        };

        card_shell(
            SharedString::from(format!("{}-data-card", self.element_id)),
            self.rush,
        )
        .child(header)
        .child(body)
    }
}

fn render_structured_table(
    element_id: &str,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    rush: RushTheme,
) -> AnyElement {
    let col_count = headers.len().max(1);
    let min_width = gpui::px((col_count as f32) * 116.0);
    div()
        .id(SharedString::from(format!("{element_id}-tbl-scroll")))
        .w_full()
        .bg(rush.surface)
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .child(
            v_flex()
                .w_full()
                .min_w(min_width)
                .child(
                    h_flex()
                        .w_full()
                        .bg(rush.sunken)
                        .border_b_1()
                        .border_color(rush.border)
                        .children(headers.into_iter().map(|head| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_1p5()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text_muted)
                                .child(head)
                        })),
                )
                .children(rows.into_iter().enumerate().map(|(ix, row)| {
                    h_flex()
                        .w_full()
                        .when(ix > 0, |r| r.border_t_1().border_color(rush.hair))
                        .hover(|s| s.bg(rush.fill.opacity(0.45)))
                        .children(row.into_iter().map(|cell| {
                            let is_null = cell == "null" || cell.is_empty();
                            let is_num = !cell.is_empty() && cell.parse::<f64>().is_ok();
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_1p5()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .tabular_nums()
                                .text_color(if is_null {
                                    rush.text_subtle
                                } else if is_num {
                                    rush.accent_text
                                } else {
                                    rush.text
                                })
                                .child(if cell.is_empty() {
                                    "—".to_owned()
                                } else {
                                    cell
                                })
                        }))
                })),
        )
        .into_any_element()
}

fn render_structured_tree(value: &Value, depth: usize, rush: RushTheme) -> AnyElement {
    if depth >= MAX_TREE_DEPTH {
        return div()
            .px_3()
            .py_2()
            .font(mono_font(FontWeight::NORMAL))
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .child(value.to_string())
            .into_any_element();
    }

    match value {
        Value::Object(map) => render_object_rows(map, depth, rush),
        Value::Array(arr) => v_flex()
            .w_full()
            .when(depth == 0, |c| c.px_3().py_2())
            .gap_1()
            .children(
                arr.iter()
                    .take(MAX_ARRAY_ITEMS)
                    .enumerate()
                    .map(|(ix, item)| {
                        let row = h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap_2()
                            .py_1()
                            .when(ix > 0, |r| r.border_t_1().border_color(rush.hair))
                            .child(
                                div()
                                    .min_w(gpui::px(26.0))
                                    .flex_shrink_0()
                                    .type_size(TYPE_MICRO)
                                    .tabular_nums()
                                    .text_color(rush.text_subtle)
                                    .child(format!("[{ix}]")),
                            );
                        if matches!(item, Value::Object(_) | Value::Array(_)) {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .pl_2()
                                    .border_l_1()
                                    .border_color(rush.hair)
                                    .child(render_structured_tree(item, depth + 1, rush)),
                            )
                            .into_any_element()
                        } else {
                            row.child(render_scalar_chip(item, rush)).into_any_element()
                        }
                    }),
            )
            .into_any_element(),
        scalar => div()
            .px_3()
            .py_2()
            .child(render_scalar_chip(scalar, rush))
            .into_any_element(),
    }
}

fn render_object_rows(map: &Map<String, Value>, depth: usize, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .when(depth == 0, |c| c.px_3().py_1p5())
        .children(map.iter().enumerate().map(|(ix, (key, val))| {
            let is_container = matches!(val, Value::Object(_) | Value::Array(_));
            if !is_container {
                return h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .py_1p5()
                    .when(ix > 0, |r| r.border_t_1().border_color(rush.hair))
                    .child(
                        div()
                            .flex_shrink_0()
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text_muted)
                            .child(key.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .justify_end()
                            .child(render_scalar_chip(val, rush)),
                    )
                    .into_any_element();
            }

            let count_label = match val {
                Value::Object(m) => format!("{} keys", m.len()),
                Value::Array(a) => format!("{} items", a.len()),
                _ => String::new(),
            };
            v_flex()
                .w_full()
                .min_w_0()
                .py_1p5()
                .gap_1()
                .when(ix > 0, |r| r.border_t_1().border_color(rush.hair))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text_muted)
                                .child(key.clone()),
                        )
                        .child(tag(count_label, TagTone::Neutral, &rush)),
                )
                .child(
                    div()
                        .w_full()
                        .pl_3()
                        .border_l_1()
                        .border_color(rush.hair)
                        .child(render_structured_tree(val, depth + 1, rush)),
                )
                .into_any_element()
        }))
        .into_any_element()
}

fn render_scalar_chip(val: &Value, rush: RushTheme) -> AnyElement {
    match val {
        Value::Null => div()
            .px_1p5()
            .py_0p5()
            .rounded(RADIUS_SM)
            .bg(rush.fill)
            .type_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child("null")
            .into_any_element(),
        Value::Bool(true) => tag("true", TagTone::Success, &rush).into_any_element(),
        Value::Bool(false) => tag("false", TagTone::Neutral, &rush).into_any_element(),
        Value::Number(n) => div()
            .font(mono_font(FontWeight::MEDIUM))
            .type_size(TYPE_MICRO)
            .tabular_nums()
            .text_color(rush.accent_text)
            .child(n.to_string())
            .into_any_element(),
        Value::String(s) => div()
            .min_w_0()
            .type_size(TYPE_MICRO)
            .text_color(rush.text)
            .child(if s.is_empty() {
                "\"\"".to_owned()
            } else {
                s.clone()
            })
            .into_any_element(),
        other => div()
            .font(mono_font(FontWeight::NORMAL))
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .child(other.to_string())
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_csv_with_quotes_and_tsv() {
        let csv = "name,role,score\n\"Alice, Nguyen\",Engineer,98\n\"Bob \"\"B\"\"\",PM,87\n";
        assert_eq!(
            parse_structured_data("csv", csv),
            Some(StructuredData::Table {
                headers: vec!["name".into(), "role".into(), "score".into()],
                rows: vec![
                    vec!["Alice, Nguyen".into(), "Engineer".into(), "98".into()],
                    vec!["Bob \"B\"".into(), "PM".into(), "87".into()],
                ],
            })
        );

        let tsv = "k\tv\na\t1\n";
        assert_eq!(
            parse_structured_data("tsv", tsv),
            Some(StructuredData::Table {
                headers: vec!["k".into(), "v".into()],
                rows: vec![vec!["a".into(), "1".into()]],
            })
        );
    }

    #[test]
    fn promotes_object_arrays_to_tables_and_keeps_nested_configs_as_trees() {
        let json_rows =
            r#"[{"service":"api","latency_ms":42,"ok":true},{"service":"db","latency_ms":11}]"#;
        assert_eq!(
            parse_structured_data("json", json_rows),
            Some(StructuredData::Table {
                headers: vec!["service".into(), "latency_ms".into(), "ok".into()],
                rows: vec![
                    vec!["api".into(), "42".into(), "true".into()],
                    vec!["db".into(), "11".into(), "".into()],
                ],
            })
        );

        let yaml_cfg = "app: RushDino\nfeatures:\n  native_ui: true\n  max_nodes: 150\n";
        match parse_structured_data("yaml", yaml_cfg) {
            Some(StructuredData::Tree(val)) => {
                assert_eq!(val["app"], "RushDino");
                assert_eq!(val["features"]["native_ui"], true);
            }
            other => panic!("expected tree, got {other:?}"),
        }

        let toml_cfg = "[server]\nport = 8080\nhost = \"127.0.0.1\"\n";
        match parse_structured_data("toml", toml_cfg) {
            Some(StructuredData::Tree(val)) => {
                assert_eq!(val["server"]["port"], 8080);
            }
            other => panic!("expected toml tree, got {other:?}"),
        }
    }
}
