//! Expression semantics and the plain-text fallback. The web evaluator in
//! `web/src/features/inline-ui/evaluate.ts` must give the same results.
use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{UiExpr, UiNode, expr::number_value, markup::RawSegment};

pub type Scope = BTreeMap<String, Value>;

pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64()
}

fn plain_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{}", value as i128)
    } else {
        format!("{value}")
    }
}

pub fn display_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.as_f64().map(plain_number).unwrap_or_default(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(display_string)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => value.to_string(),
    }
}

fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equal(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| equal(x, y)))
        }
        _ => left == right,
    }
}

/// Rounds half away from zero to `digits` decimals.
fn round_to(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (value.abs() * factor + 0.5).floor() / factor * value.signum()
}

fn digits_arg(args: &[Value], index: usize, default: i32) -> i32 {
    args.get(index)
        .and_then(number)
        .map_or(default, |digits| digits.clamp(0.0, 10.0) as i32)
}

/// Fixed decimals with `,` thousands separators when `grouped`.
fn fixed_string(value: f64, digits: i32, grouped: bool, trim: bool) -> String {
    let rounded = round_to(value, digits);
    let text = format!("{:.*}", digits as usize, rounded.abs());
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut integer = integer.to_owned();
    if grouped {
        let mut out = String::new();
        for (index, ch) in integer.chars().enumerate() {
            if index > 0 && (integer.len() - index) % 3 == 0 {
                out.push(',');
            }
            out.push(ch);
        }
        integer = out;
    }
    let fraction = if trim {
        fraction.trim_end_matches('0')
    } else {
        fraction
    };
    let sign = if rounded < 0.0 { "-" } else { "" };
    if fraction.is_empty() {
        format!("{sign}{integer}")
    } else {
        format!("{sign}{integer}.{fraction}")
    }
}

fn numbers(args: &[Value]) -> Vec<f64> {
    let values: Vec<&Value> = match args {
        [Value::Array(items)] => items.iter().collect(),
        _ => args.iter().collect(),
    };
    values.into_iter().filter_map(number).collect()
}

fn column(args: &[Value]) -> Vec<f64> {
    let Some(Value::Array(items)) = args.first() else {
        return Vec::new();
    };
    let key = args.get(1).and_then(Value::as_str);
    items
        .iter()
        .filter_map(|item| match key {
            Some(key) => item.get(key).and_then(number),
            None => number(item),
        })
        .collect()
}

fn call(function: &str, args: &[Value]) -> Value {
    let first = args.first().and_then(number);
    match function {
        "round" => first.map_or(Value::Null, |n| {
            number_value(round_to(n, digits_arg(args, 1, 0)))
        }),
        "floor" => first.map_or(Value::Null, |n| number_value(n.floor())),
        "ceil" => first.map_or(Value::Null, |n| number_value(n.ceil())),
        "abs" => first.map_or(Value::Null, |n| number_value(n.abs())),
        "min" => numbers(args)
            .into_iter()
            .reduce(f64::min)
            .map_or(Value::Null, number_value),
        "max" => numbers(args)
            .into_iter()
            .reduce(f64::max)
            .map_or(Value::Null, number_value),
        "sum" => number_value(column(args).iter().sum()),
        "avg" => {
            let values = column(args);
            if values.is_empty() {
                Value::Null
            } else {
                number_value(values.iter().sum::<f64>() / values.len() as f64)
            }
        }
        "len" => number_value(match args.first() {
            Some(Value::Array(items)) => items.len() as f64,
            Some(Value::String(text)) => text.chars().count() as f64,
            Some(Value::Object(map)) => map.len() as f64,
            _ => 0.0,
        }),
        "format" => match first {
            Some(n) => Value::String(match args.get(1).and_then(number) {
                Some(_) => fixed_string(n, digits_arg(args, 1, 0), true, false),
                None => fixed_string(n, 2, true, true),
            }),
            None => Value::String(args.first().map(display_string).unwrap_or_default()),
        },
        "fixed" => first.map_or(Value::Null, |n| {
            Value::String(fixed_string(n, digits_arg(args, 1, 0), false, false))
        }),
        "percent" => first.map_or(Value::Null, |n| {
            Value::String(format!(
                "{}%",
                fixed_string(n * 100.0, digits_arg(args, 1, 0), true, false)
            ))
        }),
        "join" => match args.first() {
            Some(Value::Array(items)) => Value::String(
                items
                    .iter()
                    .map(display_string)
                    .collect::<Vec<_>>()
                    .join(args.get(1).and_then(Value::as_str).unwrap_or(", ")),
            ),
            other => Value::String(other.map(display_string).unwrap_or_default()),
        },
        "includes" => Value::Bool(match (args.first(), args.get(1)) {
            (Some(Value::Array(items)), Some(needle)) => {
                items.iter().any(|item| equal(item, needle))
            }
            (Some(Value::String(text)), Some(needle)) => text.contains(&display_string(needle)),
            _ => false,
        }),
        "str" => Value::String(args.first().map(display_string).unwrap_or_default()),
        _ => Value::Null,
    }
}

fn binary(operator: &str, left: &Value, right: &Value) -> Value {
    let pair = number(left).zip(number(right));
    match operator {
        "+" if left.is_string() || right.is_string() => {
            Value::String(display_string(left) + &display_string(right))
        }
        "+" => pair.map_or(Value::Null, |(a, b)| number_value(a + b)),
        "-" => pair.map_or(Value::Null, |(a, b)| number_value(a - b)),
        "*" => pair.map_or(Value::Null, |(a, b)| number_value(a * b)),
        "/" => pair
            .filter(|(_, b)| *b != 0.0)
            .map_or(Value::Null, |(a, b)| number_value(a / b)),
        "%" => pair
            .filter(|(_, b)| *b != 0.0)
            .map_or(Value::Null, |(a, b)| number_value(a % b)),
        "==" => Value::Bool(equal(left, right)),
        "!=" => Value::Bool(!equal(left, right)),
        "<" | "<=" | ">" | ">=" => {
            let ordering = match (left, right) {
                (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
                _ => pair.and_then(|(a, b)| a.partial_cmp(&b)),
            };
            Value::Bool(ordering.is_some_and(|ordering| match operator {
                "<" => ordering.is_lt(),
                "<=" => ordering.is_le(),
                ">" => ordering.is_gt(),
                _ => ordering.is_ge(),
            }))
        }
        _ => Value::Null,
    }
}

pub fn evaluate(expr: &UiExpr, scope: &Scope) -> Value {
    match expr {
        UiExpr::Lit { value } => value.clone(),
        UiExpr::Array { items } => {
            Value::Array(items.iter().map(|item| evaluate(item, scope)).collect())
        }
        UiExpr::Object { entries } => {
            let mut map = Map::new();
            for entry in entries {
                map.insert(entry.key.clone(), evaluate(&entry.value, scope));
            }
            Value::Object(map)
        }
        UiExpr::Name { name } => scope.get(name).cloned().unwrap_or(Value::Null),
        UiExpr::Member { object, property } => match evaluate(object, scope) {
            Value::Object(map) => map.get(property).cloned().unwrap_or(Value::Null),
            Value::Array(items) if property == "length" => number_value(items.len() as f64),
            Value::String(text) if property == "length" => {
                number_value(text.chars().count() as f64)
            }
            _ => Value::Null,
        },
        UiExpr::Index { object, index } => {
            let index = evaluate(index, scope);
            match evaluate(object, scope) {
                Value::Array(items) => index
                    .as_f64()
                    .filter(|i| i.fract() == 0.0 && *i >= 0.0)
                    .and_then(|i| items.get(i as usize).cloned())
                    .unwrap_or(Value::Null),
                Value::Object(map) => map
                    .get(&display_string(&index))
                    .cloned()
                    .unwrap_or(Value::Null),
                _ => Value::Null,
            }
        }
        UiExpr::Unary { operator, argument } => {
            let value = evaluate(argument, scope);
            match operator.as_str() {
                "!" => Value::Bool(!truthy(&value)),
                "-" => number(&value).map_or(Value::Null, |n| number_value(-n)),
                _ => Value::Null,
            }
        }
        UiExpr::Binary {
            operator,
            left,
            right,
        } => {
            let left = evaluate(left, scope);
            match operator.as_str() {
                "&&" => {
                    if truthy(&left) {
                        evaluate(right, scope)
                    } else {
                        left
                    }
                }
                "||" => {
                    if truthy(&left) {
                        left
                    } else {
                        evaluate(right, scope)
                    }
                }
                _ => binary(operator, &left, &evaluate(right, scope)),
            }
        }
        UiExpr::Cond {
            test,
            then,
            otherwise,
        } => {
            if truthy(&evaluate(test, scope)) {
                evaluate(then, scope)
            } else {
                evaluate(otherwise, scope)
            }
        }
        UiExpr::Call { function, args } => {
            let args = args
                .iter()
                .map(|arg| evaluate(arg, scope))
                .collect::<Vec<_>>();
            call(function, &args)
        }
    }
}

fn declare(nodes: &[UiNode], scope: &mut Scope) {
    for node in nodes {
        if let UiNode::Element {
            component,
            props,
            children,
        } = node
        {
            if component == "State" || component == "Let" {
                if let Some(name) = props.get("name").and_then(|name| match name {
                    UiExpr::Lit {
                        value: Value::String(name),
                    } => Some(name.clone()),
                    _ => None,
                }) {
                    let value = props
                        .get("value")
                        .map_or(Value::Null, |value| evaluate(value, scope));
                    scope.insert(name, value);
                }
            }
            declare(children, scope);
        }
    }
}

/// `State` and `Let` values in document order, across every block of a reply.
pub(crate) fn initial_scope(segments: &[RawSegment]) -> Scope {
    let mut scope = Scope::new();
    for segment in segments {
        if let RawSegment::Ui(nodes) = segment {
            declare(nodes, &mut scope);
        }
    }
    scope
}

pub(crate) fn fallback_text(nodes: &[UiNode], scope: &Scope) -> String {
    let mut lines = Vec::new();
    for node in nodes {
        render(node, scope, &mut lines);
    }
    lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn text_of(nodes: &[UiNode], scope: &Scope) -> String {
    nodes
        .iter()
        .map(|node| match node {
            UiNode::Text { parts } => parts
                .iter()
                .map(|part| display_string(&evaluate(part, scope)))
                .collect::<String>(),
            UiNode::Element { children, .. } => text_of(children, scope),
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn option_label(option: &Value) -> String {
    match option {
        Value::Object(map) => map
            .get("label")
            .or_else(|| map.get("value"))
            .map(display_string)
            .unwrap_or_default(),
        other => display_string(other),
    }
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::String(key) => vec![key.clone()],
        Value::Array(items) => items.iter().map(display_string).collect(),
        _ => Vec::new(),
    }
}

fn render(node: &UiNode, scope: &Scope, lines: &mut Vec<String>) {
    let UiNode::Element {
        component,
        props,
        children,
    } = node
    else {
        lines.push(text_of(std::slice::from_ref(node), scope));
        return;
    };
    let prop = |name: &str| {
        props
            .get(name)
            .map_or(Value::Null, |value| evaluate(value, scope))
    };
    let text = |name: &str| display_string(&prop(name));
    let bound = || {
        props
            .get("bind")
            .and_then(|bind| match bind {
                UiExpr::Lit {
                    value: Value::String(name),
                } => scope.get(name).cloned(),
                _ => None,
            })
            .unwrap_or(Value::Null)
    };
    match component.as_str() {
        "Heading" | "Text" | "Badge" => lines.push(text_of(children, scope)),
        "Stack" | "Grid" => {
            for child in children {
                render(child, scope, lines);
            }
        }
        "Section" | "Callout" => {
            lines.push(text("title"));
            lines.push(text("description"));
            for child in children {
                render(child, scope, lines);
            }
        }
        "Metric" => {
            let hint = text("hint");
            let mut line = format!("{}: {}", text("label"), text("value"));
            if !hint.is_empty() {
                line.push_str(&format!(" ({hint})"));
            }
            lines.push(line);
        }
        "Progress" => {
            let label = text("label");
            let max = prop("max");
            lines.push(format!(
                "{}: {} / {}",
                if label.is_empty() {
                    "Progress".to_owned()
                } else {
                    label
                },
                text("value"),
                if max.is_null() {
                    "100".to_owned()
                } else {
                    display_string(&max)
                }
            ));
        }
        "List" => {
            if let Value::Array(items) = prop("items") {
                let ordered = truthy(&prop("ordered"));
                for (index, item) in items.iter().enumerate() {
                    let marker = if ordered {
                        format!("{}.", index + 1)
                    } else {
                        "-".to_owned()
                    };
                    lines.push(format!("{marker} {}", display_string(item)));
                }
            }
        }
        "Table" => render_table(&prop("columns"), &prop("rows"), lines),
        "BarChart" | "LineChart" => {
            lines.push(text("title"));
            let x = prop("x").as_str().unwrap_or("label").to_owned();
            let ys = match keys(&prop("y")) {
                ys if ys.is_empty() => vec!["value".to_owned()],
                ys => ys,
            };
            if let Value::Array(rows) = prop("data") {
                for row in rows {
                    let values = if ys.len() == 1 {
                        display_string(row.get(&ys[0]).unwrap_or(&Value::Null))
                    } else {
                        ys.iter()
                            .map(|y| {
                                format!(
                                    "{y} {}",
                                    display_string(row.get(y).unwrap_or(&Value::Null))
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    lines.push(format!(
                        "{}: {values}",
                        display_string(row.get(&x).unwrap_or(&Value::Null))
                    ));
                }
            }
        }
        "PieChart" => {
            lines.push(text("title"));
            let label = prop("label").as_str().unwrap_or("label").to_owned();
            let value = prop("value").as_str().unwrap_or("value").to_owned();
            if let Value::Array(rows) = prop("data") {
                for row in rows {
                    lines.push(format!(
                        "{}: {}",
                        display_string(row.get(&label).unwrap_or(&Value::Null)),
                        display_string(row.get(&value).unwrap_or(&Value::Null))
                    ));
                }
            }
        }
        "Slider" => lines.push(format!(
            "{}: {}{}",
            text("label"),
            display_string(&bound()),
            text("suffix")
        )),
        "Toggle" => lines.push(format!(
            "{}: {}",
            text("label"),
            if truthy(&bound()) { "on" } else { "off" }
        )),
        "Select" | "Choice" => {
            if let Value::Array(options) = prop("options") {
                let options = options
                    .iter()
                    .map(option_label)
                    .collect::<Vec<_>>()
                    .join(", ");
                let label = text("label");
                lines.push(if label.is_empty() {
                    format!("Options: {options}")
                } else {
                    format!("{label} ({options})")
                });
            }
        }
        _ => {}
    }
}

fn render_table(columns: &Value, rows: &Value, lines: &mut Vec<String>) {
    let Value::Array(rows) = rows else {
        return;
    };
    let mut keys = Vec::new();
    let mut labels = Vec::new();
    if let Value::Array(columns) = columns {
        for column in columns {
            match column {
                Value::Object(map) => {
                    let key = map.get("key").map(display_string).unwrap_or_default();
                    labels.push(map.get("label").map_or(key.clone(), display_string));
                    keys.push(key);
                }
                other => {
                    keys.push(display_string(other));
                    labels.push(display_string(other));
                }
            }
        }
    } else if let Some(Value::Object(first)) = rows.first() {
        keys = first.keys().cloned().collect();
        labels = keys.clone();
    }
    if !labels.is_empty() {
        lines.push(labels.join(" | "));
    }
    for row in rows {
        let cells = match row {
            Value::Array(cells) => cells.iter().map(display_string).collect::<Vec<_>>(),
            Value::Object(map) => keys
                .iter()
                .map(|key| map.get(key).map(display_string).unwrap_or_default())
                .collect(),
            other => vec![display_string(other)],
        };
        lines.push(cells.join(" | "));
    }
}
