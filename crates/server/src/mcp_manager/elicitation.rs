//! What a 2026-07-28 server asks before it finishes a call (multi round-trip requests): an
//! `input_required` result, the form elicitation in it shown to the operator as a card, and
//! the operator's answer sent back as the server's `ElicitResult` on the retry.
//!
//! RushDino declares form elicitation only. Every question goes to the operator: nothing is
//! answered for them and no answer is kept for a later call, as hosts such as Gmail require.

use serde_json::{json, Map, Value};

use rushdino_agent::{
    InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind, InputRequestResult,
    InputRequestSpec, InputRequestStatus,
};

/// How many times one call may come back asking for input before RushDino gives up.
pub(super) const MAX_ROUNDS: usize = 3;

const MAX_TITLE: usize = 240;
const MAX_DESCRIPTION: usize = 1024;
const MAX_LABEL: usize = 160;
const MAX_FIELDS: usize = 32;
const MAX_CHOICES: usize = 64;
const MAX_CHOICE_VALUE: usize = 256;

/// An `input_required` result: what the server asks, keyed by its own ids, and the state the
/// retry must echo.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct InputRequired {
    pub(super) requests: Vec<(String, Value)>,
    pub(super) state: Option<String>,
}

impl InputRequired {
    /// `None` when `result` is not an `input_required` result.
    pub(super) fn from_result(result: &Value) -> Option<anyhow::Result<Self>> {
        if result.get("resultType").and_then(Value::as_str) != Some("input_required") {
            return None;
        }
        let requests: Vec<(String, Value)> = match result.get("inputRequests") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Some(other) => {
                return Some(Err(anyhow::anyhow!(
                    "the MCP server sent inputRequests that are not a map: {other}"
                )))
            }
        };
        let state = match result.get("requestState") {
            None | Some(Value::Null) => None,
            Some(Value::String(state)) => Some(state.clone()),
            Some(other) => {
                return Some(Err(anyhow::anyhow!(
                    "the MCP server sent a requestState that is not a string: {other}"
                )))
            }
        };
        if requests.is_empty() && state.is_none() {
            return Some(Err(anyhow::anyhow!(
                "the MCP server asked for input without saying what it needs"
            )));
        }
        Some(Ok(Self { requests, state }))
    }
}

/// What the retry of a call carries: the answers by request id and the server's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Retry {
    pub(super) responses: Map<String, Value>,
    pub(super) state: Option<String>,
}

impl Retry {
    /// Adds the retry's fields to a request's `params`.
    pub(super) fn add_to(&self, params: &mut Value) {
        let Some(object) = params.as_object_mut() else {
            return;
        };
        if !self.responses.is_empty() {
            object.insert(
                "inputResponses".to_owned(),
                Value::Object(self.responses.clone()),
            );
        }
        if let Some(state) = &self.state {
            object.insert("requestState".to_owned(), Value::String(state.clone()));
        }
    }
}

/// Who is asking, for the card.
pub(super) struct Asker<'a> {
    /// The bot whose call it is, `main` for Main.
    pub(super) bot: &'a str,
    /// The connector's name.
    pub(super) server: &'a str,
    /// The tool as the server names it.
    pub(super) tool: &'a str,
}

/// One elicitation as a card, and how to read the operator's answer back.
#[derive(Debug)]
pub(super) struct Form {
    pub(super) spec: InputRequestSpec,
    fields: Vec<(String, Kind)>,
}

/// How an answer to a field becomes the value the server's schema asks for.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Choice(Vec<String>),
    Choices(Vec<String>),
    Text,
    Integer,
    Number,
    Boolean,
}

/// The operator's answer, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Answer {
    pub(super) result: Value,
    /// The operator said no: declined, dismissed or picked a deny choice.
    pub(super) refused: bool,
}

/// Turns the request with id `key` into a card. `Err` says, for the bot, why it cannot be
/// shown.
pub(super) fn form_for(asker: &Asker<'_>, key: &str, request: &Value) -> Result<Form, String> {
    let server = asker.server;
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if method != "elicitation/create" {
        return Err(format!(
            "{server} asked for '{method}', which RushDino does not offer"
        ));
    }
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let mode = params.get("mode").and_then(Value::as_str).unwrap_or("form");
    if mode != "form" {
        return Err(format!(
            "{server} asked to open a link ({mode} elicitation), which RushDino does not offer"
        ));
    }
    let message = plain_text(
        params
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let schema = params
        .get("requestedSchema")
        .cloned()
        .unwrap_or(Value::Null);
    let properties = match schema.get("properties") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(format!("{server} sent a form RushDino cannot read")),
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if properties.len() > MAX_FIELDS {
        return Err(format!("{server} sent a form with too many fields to show"));
    }
    let who = if asker.bot == "main" {
        "Main"
    } else {
        asker.bot
    };
    let context = format!("{who} is calling {} on {server}.", asker.tool);
    let mut fields = Vec::new();
    let mut specs = Vec::new();
    for (name, property) in &properties {
        let (spec, kind) = field_for(name, property, required.contains(&name.as_str()))
            .ok_or_else(|| {
                format!("{server} asked for '{name}' in a form RushDino cannot show ({key})")
            })?;
        specs.push(spec);
        fields.push((name.clone(), kind));
    }
    let single_choice = specs.len() == 1 && matches!(fields[0].1, Kind::Choice(_));
    let spec = if single_choice {
        // One choice, such as Gmail's approval: a question with one button per choice.
        let field = &specs[0];
        let title = if field.label != field.name {
            field.label.clone()
        } else if !message.is_empty() {
            first_line(&message)
        } else {
            format!("{server} asks {who} a question")
        };
        InputRequestSpec {
            version: 1,
            columns: 1,
            kind: InputRequestKind::Question,
            title: clip(&title, MAX_TITLE),
            description: Some(describe(&message, &context)),
            submit_label: None,
            cancel_label: None,
            fields: specs,
            sections: Vec::new(),
        }
    } else {
        InputRequestSpec {
            version: 1,
            columns: 1,
            kind: InputRequestKind::Form,
            title: clip(&format!("{server} asks {who} for details"), MAX_TITLE),
            description: Some(describe(&message, &context)),
            submit_label: Some(clip(&format!("Send to {server}"), MAX_LABEL)),
            cancel_label: Some("Decline".to_owned()),
            fields: specs,
            sections: Vec::new(),
        }
    };
    Ok(Form { spec, fields })
}

impl Form {
    /// The `ElicitResult` for the operator's answer.
    pub(super) fn answer(&self, answer: &InputRequestResult) -> Answer {
        let refused = |action: &str| Answer {
            result: json!({ "action": action }),
            refused: true,
        };
        if answer.status == InputRequestStatus::Cancelled {
            return refused("cancel");
        }
        let values = answer.values.as_ref().and_then(Value::as_object);
        let mut content = Map::new();
        let mut denied = false;
        for (name, kind) in &self.fields {
            let Some(value) = values.and_then(|values| values.get(name)) else {
                continue;
            };
            if value.is_null() || value.as_str() == Some("") {
                continue;
            }
            let converted = match kind {
                Kind::Choice(allowed) => {
                    let choice = value.as_str().unwrap_or_default();
                    if !allowed.iter().any(|a| a == choice) {
                        // An answer typed in instead of a choice: not a yes.
                        return refused("decline");
                    }
                    denied |= choice.to_ascii_uppercase().starts_with("DENY");
                    Some(Value::String(choice.to_owned()))
                }
                Kind::Choices(allowed) => value.as_array().map(|items| {
                    Value::Array(
                        items
                            .iter()
                            .filter(|item| {
                                item.as_str()
                                    .is_some_and(|item| allowed.iter().any(|a| a == item))
                            })
                            .cloned()
                            .collect(),
                    )
                }),
                Kind::Text => value.as_str().map(|text| Value::String(text.to_owned())),
                Kind::Integer => value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|t| t.trim().parse().ok()))
                    .map(Value::from),
                Kind::Number => value
                    .as_f64()
                    .or_else(|| value.as_str().and_then(|t| t.trim().parse().ok()))
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number),
                Kind::Boolean => value.as_bool().map(Value::Bool),
            };
            match converted {
                Some(converted) => {
                    content.insert(name.clone(), converted);
                }
                None => return refused("decline"),
            }
        }
        Answer {
            result: json!({ "action": "accept", "content": content }),
            refused: denied,
        }
    }
}

/// One schema property as a card field. `None` for what the card cannot show (objects,
/// arrays of free values).
fn field_for(name: &str, property: &Value, required: bool) -> Option<(InputFieldSpec, Kind)> {
    let label = property
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(name);
    let description = property
        .get("description")
        .and_then(Value::as_str)
        .map(|d| clip(&plain_text(d), MAX_DESCRIPTION))
        .filter(|d| !d.is_empty());
    let kind_name = property.get("type").and_then(Value::as_str).unwrap_or("");
    let mut field = InputFieldSpec {
        name: clip(name, 64),
        label: clip(label, MAX_LABEL),
        description,
        field_type: InputFieldType::Text,
        required,
        placeholder: None,
        default_value: None,
        min: None,
        max: None,
        min_length: None,
        max_length: None,
        options: Vec::new(),
        section: None,
        visible_when: None,
    };
    if field.name != name {
        return None;
    }
    let kind = match kind_name {
        "string" => match choices(property) {
            Some(options) => {
                let values = options.iter().map(|o| o.value.clone()).collect();
                field.field_type = InputFieldType::Select;
                field.options = options;
                Kind::Choice(values)
            }
            None => {
                field.field_type = match property.get("format").and_then(Value::as_str) {
                    Some("date") => InputFieldType::Date,
                    _ => InputFieldType::Text,
                };
                if field.field_type == InputFieldType::Text {
                    field.min_length = property
                        .get("minLength")
                        .and_then(Value::as_u64)
                        .map(|n| n.min(4096) as usize);
                    field.max_length = property
                        .get("maxLength")
                        .and_then(Value::as_u64)
                        .map(|n| n.min(4096) as usize);
                }
                Kind::Text
            }
        },
        "integer" => {
            field.field_type = InputFieldType::Number;
            field.min = property.get("minimum").and_then(Value::as_i64);
            field.max = property.get("maximum").and_then(Value::as_i64);
            Kind::Integer
        }
        "number" => {
            field.placeholder = Some("A number".to_owned());
            Kind::Number
        }
        "boolean" => {
            field.field_type = InputFieldType::Boolean;
            field.required = false;
            Kind::Boolean
        }
        "array" => {
            let options = property.get("items").and_then(choices)?;
            let values = options.iter().map(|o| o.value.clone()).collect();
            field.field_type = InputFieldType::Multiselect;
            field.options = options;
            Kind::Choices(values)
        }
        _ => return None,
    };
    if let Some(default) = property.get("default") {
        field.default_value = match (&kind, default) {
            (Kind::Choice(values), Value::String(d)) if values.contains(d) => Some(default.clone()),
            (Kind::Text, Value::String(_)) => Some(default.clone()),
            (Kind::Boolean, Value::Bool(_)) => Some(default.clone()),
            (Kind::Integer, Value::Number(n)) if n.as_i64().is_some() => Some(default.clone()),
            (Kind::Number, Value::Number(n)) => Some(Value::String(n.to_string())),
            _ => None,
        };
    }
    Some((field, kind))
}

/// A string schema's choices: `enum` (with Gmail's parallel `enumNames`), or `oneOf`/`anyOf`
/// of `const` and `title`.
fn choices(schema: &Value) -> Option<Vec<InputFieldOption>> {
    let mut options = Vec::new();
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        let names = schema.get("enumNames").and_then(Value::as_array);
        for (index, value) in values.iter().enumerate() {
            let value = value.as_str()?;
            let label = names
                .and_then(|names| names.get(index))
                .and_then(Value::as_str)
                .unwrap_or(value);
            options.push(option(label, value));
        }
    } else {
        let list = schema
            .get("oneOf")
            .or_else(|| schema.get("anyOf"))
            .and_then(Value::as_array)?;
        for item in list {
            let value = item.get("const").and_then(Value::as_str)?;
            let label = item.get("title").and_then(Value::as_str).unwrap_or(value);
            options.push(option(label, value));
        }
    }
    let valid = !options.is_empty()
        && options.len() <= MAX_CHOICES
        && options
            .iter()
            .all(|o| !o.value.is_empty() && o.value.chars().count() <= MAX_CHOICE_VALUE);
    valid.then_some(options)
}

fn option(label: &str, value: &str) -> InputFieldOption {
    let label = plain_text(label);
    InputFieldOption {
        label: clip(if label.is_empty() { value } else { &label }, MAX_LABEL),
        value: value.to_owned(),
    }
}

/// The server's message, then who is asking, within the card's length.
fn describe(message: &str, context: &str) -> String {
    if message.is_empty() {
        return clip(context, MAX_DESCRIPTION);
    }
    let room = MAX_DESCRIPTION.saturating_sub(context.chars().count() + 2);
    format!("{}\n\n{context}", clip(message, room))
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// `text` cut to `max` characters, ending with an ellipsis when cut.
fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Markdown as the plain text a card shows: no emphasis marks, headings or code ticks, and
/// a link as its text followed by its address.
pub(super) fn plain_text(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    for line in markdown.lines() {
        let line = line.trim_start_matches('#').trim_start();
        out.push_str(
            &unlink(line)
                .replace("**", "")
                .replace("__", "")
                .replace('`', ""),
        );
        out.push('\n');
    }
    out.trim().to_owned()
}

fn unlink(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|i| open + i) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|i| close + i) else {
            break;
        };
        out.push_str(&rest[..open]);
        let text = &rest[open + 1..close];
        let url = &rest[close + 2..end];
        out.push_str(text);
        if !url.is_empty() && url != text {
            out.push_str(" (");
            out.push_str(url);
            out.push(')');
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "elicitation_tests.rs"]
mod tests;
