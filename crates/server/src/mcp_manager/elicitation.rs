//! What a 2026-07-28 server asks before it finishes a call (multi round-trip requests): an
//! `input_required` result, the form elicitation in it put to the operator as questions one at
//! a time (choices on the card, anything typed through the chat), and the answers sent back as
//! the server's `ElicitResult` on the retry.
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

/// How many times a question is asked when the reply is not a value its field takes.
pub(super) const MAX_ASKS_PER_QUESTION: usize = 3;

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

/// One elicitation as questions put to the operator one at a time, and how to read their
/// answers back.
#[derive(Debug)]
pub(super) struct Form {
    questions: Vec<Question>,
}

/// One field of an elicitation as a card: its choices, or none when the operator answers in
/// the chat.
#[derive(Debug)]
pub(super) struct Question {
    pub(super) spec: InputRequestSpec,
    name: String,
    kind: Kind,
    limits: Limits,
}

/// What the server's schema allows for a typed answer, checked before it is sent.
#[derive(Debug, Clone, Default, PartialEq)]
struct Limits {
    min_length: Option<usize>,
    max_length: Option<usize>,
    minimum: Option<i64>,
    maximum: Option<i64>,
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

/// The operator's reply to one question.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Reading {
    /// The value to send for the field.
    Value(Value),
    /// They dismissed the question: nothing more is asked.
    Dismissed,
    /// What they wrote is not a value the field takes; the reason is asked with it again.
    Unreadable(String),
}

/// How the questions of a form ended.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Outcome {
    /// Every question asked has its value, by field name.
    Answered(Map<String, Value>),
    /// The operator dismissed a question.
    Dismissed,
    /// A reply still could not be read after it was asked again.
    Unreadable,
}

/// The operator's answer, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Answer {
    pub(super) result: Value,
    /// The operator said no: declined, dismissed or picked a deny choice.
    pub(super) refused: bool,
}

/// Turns the request with id `key` into questions. `Err` says, for the bot, why it cannot be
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
    for (name, property) in &properties {
        let field =
            field_for(name, property, required.contains(&name.as_str())).ok_or_else(|| {
                format!("{server} asked for '{name}' in a form RushDino cannot show ({key})")
            })?;
        fields.push(field);
    }
    // Only what the server needs is asked; it fills in the rest itself. A form that needs
    // nothing is asked in full, so nothing is accepted for the operator unseen.
    if fields.iter().any(|(spec, ..)| spec.required) {
        fields.retain(|(spec, ..)| spec.required);
    }
    let count = fields.len();
    let questions = fields
        .into_iter()
        .enumerate()
        .map(|(index, (field, kind, limits))| {
            let title = question_title(&field, count, &message, server, who);
            let mut description = Vec::new();
            if let Some(detail) = field.description.clone().filter(|d| *d != title) {
                description.push(detail);
            }
            if count > 1 {
                description.push(format!("Question {} of {count}.", index + 1));
            }
            description.push(describe(&message, &context));
            let name = field.name.clone();
            Question {
                spec: InputRequestSpec {
                    version: 1,
                    columns: 1,
                    kind: InputRequestKind::Question,
                    title: clip(&title, MAX_TITLE),
                    description: Some(clip(&description.join("\n\n"), MAX_DESCRIPTION)),
                    submit_label: None,
                    cancel_label: Some("Decline".to_owned()),
                    fields: vec![InputFieldSpec {
                        description: None,
                        default_value: None,
                        ..field
                    }],
                    sections: Vec::new(),
                },
                name,
                kind,
                limits,
            }
        })
        .collect();
    Ok(Form { questions })
}

/// A question's heading: the field's own title, else the server's message.
fn question_title(
    field: &InputFieldSpec,
    count: usize,
    message: &str,
    server: &str,
    who: &str,
) -> String {
    if field.label != field.name {
        return field.label.clone();
    }
    if count == 1 && !message.is_empty() {
        return first_line(message);
    }
    match &field.description {
        Some(description) => first_line(description),
        None if count > 1 => field.label.clone(),
        None => format!("{server} asks {who} a question"),
    }
}

impl Form {
    /// The questions, in the order they are asked.
    pub(super) fn questions(&self) -> &[Question] {
        &self.questions
    }

    /// The `ElicitResult` for how the questions ended.
    pub(super) fn answer(&self, outcome: Outcome) -> Answer {
        let refused = |action: &str| Answer {
            result: json!({ "action": action }),
            refused: true,
        };
        let content = match outcome {
            Outcome::Answered(content) => content,
            Outcome::Dismissed => return refused("cancel"),
            Outcome::Unreadable => return refused("decline"),
        };
        let denied = self.questions.iter().any(|question| {
            matches!(question.kind, Kind::Choice(_))
                && content
                    .get(&question.name)
                    .and_then(Value::as_str)
                    .is_some_and(|choice| choice.to_ascii_uppercase().starts_with("DENY"))
        });
        Answer {
            result: json!({ "action": "accept", "content": content }),
            refused: denied,
        }
    }
}

impl Question {
    /// The field this question fills.
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// The card again, saying first why the last reply could not be sent.
    pub(super) fn again(&self, why: &str) -> InputRequestSpec {
        let mut spec = self.spec.clone();
        let rest = spec.description.take().unwrap_or_default();
        spec.description = Some(clip(&format!("{why}\n\n{rest}"), MAX_DESCRIPTION));
        spec
    }

    /// The value the operator's reply gives the field.
    pub(super) fn read(&self, reply: &InputRequestResult) -> Reading {
        if reply.status == InputRequestStatus::Cancelled {
            return Reading::Dismissed;
        }
        let value = reply
            .values
            .as_ref()
            .and_then(|values| values.get(&self.name))
            .cloned()
            .unwrap_or(Value::Null);
        let text = value.as_str().map(str::trim);
        let limits = &self.limits;
        match &self.kind {
            Kind::Choice(allowed) => match text {
                Some(choice) if allowed.iter().any(|a| a == choice) => {
                    Reading::Value(Value::String(choice.to_owned()))
                }
                _ => Reading::Unreadable("Pick one of the choices.".to_owned()),
            },
            Kind::Choices(allowed) => {
                let picked: Vec<Value> = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| {
                        item.as_str()
                            .is_some_and(|i| allowed.iter().any(|a| a == i))
                    })
                    .cloned()
                    .collect();
                if picked.is_empty() {
                    Reading::Unreadable("Pick at least one of the choices.".to_owned())
                } else {
                    Reading::Value(Value::Array(picked))
                }
            }
            Kind::Boolean => match text {
                Some("true") => Reading::Value(Value::Bool(true)),
                Some("false") => Reading::Value(Value::Bool(false)),
                _ => Reading::Unreadable("Pick Yes or No.".to_owned()),
            },
            Kind::Text => {
                let text = text.unwrap_or_default();
                let length = text.chars().count();
                if limits.min_length.is_some_and(|min| length < min) || text.is_empty() {
                    let min = limits.min_length.unwrap_or(1);
                    return Reading::Unreadable(format!("Write at least {min} characters."));
                }
                if let Some(max) = limits.max_length.filter(|max| length > *max) {
                    return Reading::Unreadable(format!("Keep it to {max} characters."));
                }
                Reading::Value(Value::String(text.to_owned()))
            }
            Kind::Integer => match text.and_then(|t| t.parse::<i64>().ok()) {
                Some(n)
                    if limits.minimum.is_none_or(|min| n >= min)
                        && limits.maximum.is_none_or(|max| n <= max) =>
                {
                    Reading::Value(Value::from(n))
                }
                _ => Reading::Unreadable(match (limits.minimum, limits.maximum) {
                    (Some(min), Some(max)) => {
                        format!("Reply with a whole number from {min} to {max}.")
                    }
                    (Some(min), None) => format!("Reply with a whole number of at least {min}."),
                    (None, Some(max)) => format!("Reply with a whole number up to {max}."),
                    (None, None) => "Reply with a whole number.".to_owned(),
                }),
            },
            Kind::Number => match text
                .and_then(|t| t.parse::<f64>().ok())
                .and_then(serde_json::Number::from_f64)
            {
                Some(n) => Reading::Value(Value::Number(n)),
                None => Reading::Unreadable("Reply with a number.".to_owned()),
            },
        }
    }
}

/// One schema property as a question: choices for an enum or a yes or no, none for what the
/// operator types in the chat. `None` for what cannot be asked (objects, arrays of free values).
fn field_for(
    name: &str,
    property: &Value,
    required: bool,
) -> Option<(InputFieldSpec, Kind, Limits)> {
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
    let mut limits = Limits::default();
    let default = property.get("default");
    let kind = match kind_name {
        "string" => match choices(property) {
            Some(options) => {
                let values = options.iter().map(|o| o.value.clone()).collect();
                field.field_type = InputFieldType::Select;
                field.options = options;
                Kind::Choice(values)
            }
            None => {
                limits.min_length = property
                    .get("minLength")
                    .and_then(Value::as_u64)
                    .map(|n| n.min(4096) as usize);
                limits.max_length = property
                    .get("maxLength")
                    .and_then(Value::as_u64)
                    .map(|n| n.min(4096) as usize);
                Kind::Text
            }
        },
        "integer" => {
            limits.minimum = property.get("minimum").and_then(Value::as_i64);
            limits.maximum = property.get("maximum").and_then(Value::as_i64);
            Kind::Integer
        }
        "number" => Kind::Number,
        "boolean" => {
            field.field_type = InputFieldType::Select;
            field.options = vec![
                InputFieldOption::new("Yes", "true"),
                InputFieldOption::new("No", "false"),
            ];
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
    // The server's default is the suggested choice.
    let suggested = match default {
        Some(Value::String(value)) => Some(value.clone()),
        Some(Value::Bool(value)) => Some(value.to_string()),
        _ => None,
    };
    for option in &mut field.options {
        option.recommended = suggested.as_deref() == Some(option.value.as_str());
    }
    Some((field, kind, limits))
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
    InputFieldOption::new(
        clip(if label.is_empty() { value } else { &label }, MAX_LABEL),
        value,
    )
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
