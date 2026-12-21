use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rushdino_common::{AppError, Result};
use serde_json::Value;

use crate::system_broker::{InputFieldSpec, InputFieldType, InputRequestKind, InputRequestSpec};

pub const INPUT_SCHEMA_VERSION: u32 = 1;
const MAX_FIELDS: usize = 32;
const MAX_SECTIONS: usize = 8;
const MAX_CHOICES: usize = 64;
const MAX_SPEC_BYTES: usize = 64 * 1024;
pub(crate) const MAX_TITLE_CHARS: usize = 240;
const MAX_NAME_CHARS: usize = 64;
const MAX_LABEL_CHARS: usize = 160;
const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_PLACEHOLDER_CHARS: usize = 256;
const MAX_OPTION_VALUE_CHARS: usize = 256;
const MAX_TEXT_CHARS: usize = 4096;

pub fn validate_input_spec(spec: &InputRequestSpec) -> Result<()> {
    if spec.version != INPUT_SCHEMA_VERSION {
        return Err(validation(format!(
            "unsupported input schema version {}; supported version is {INPUT_SCHEMA_VERSION}",
            spec.version
        )));
    }
    if !matches!(spec.columns, 1 | 2) {
        return Err(validation("columns must be 1 or 2"));
    }
    validate_text("title", &spec.title, MAX_TITLE_CHARS, false)?;
    validate_optional_text(
        "description",
        spec.description.as_deref(),
        MAX_DESCRIPTION_CHARS,
    )?;
    validate_optional_text(
        "submit_label",
        spec.submit_label.as_deref(),
        MAX_LABEL_CHARS,
    )?;
    validate_optional_text(
        "cancel_label",
        spec.cancel_label.as_deref(),
        MAX_LABEL_CHARS,
    )?;

    if spec.sections.len() > MAX_SECTIONS {
        return Err(validation(format!(
            "forms may define at most {MAX_SECTIONS} sections"
        )));
    }
    let mut section_ids = HashSet::with_capacity(spec.sections.len());
    for section in &spec.sections {
        validate_text("section id", &section.id, MAX_NAME_CHARS, false)?;
        validate_text("section title", &section.title, MAX_LABEL_CHARS, false)?;
        validate_optional_text(
            "section description",
            section.description.as_deref(),
            MAX_DESCRIPTION_CHARS,
        )?;
        if !section_ids.insert(section.id.as_str()) {
            return Err(validation(format!("duplicate section id '{}'", section.id)));
        }
    }

    if spec.fields.is_empty() {
        return Err(validation("input requests require at least one field"));
    }
    if spec.fields.len() > MAX_FIELDS {
        return Err(validation(format!(
            "forms may define at most {MAX_FIELDS} fields"
        )));
    }
    match &spec.kind {
        InputRequestKind::Question if spec.fields.len() != 1 => {
            return Err(validation("question input requires exactly one field"));
        }
        InputRequestKind::Question if !spec.sections.is_empty() => {
            return Err(validation("question input does not support sections"));
        }
        InputRequestKind::Form => {}
        InputRequestKind::Question => {}
    }

    let mut fields_before = HashMap::<&str, &InputFieldSpec>::with_capacity(spec.fields.len());
    let mut names = HashSet::with_capacity(spec.fields.len());
    for field in &spec.fields {
        validate_field_definition(field)?;
        if !names.insert(field.name.as_str()) {
            return Err(validation(format!("duplicate field name '{}'", field.name)));
        }
        if let Some(section) = field.section.as_deref() {
            if !section_ids.contains(section) {
                return Err(validation(format!(
                    "field '{}' references unknown section '{section}'",
                    field.name
                )));
            }
        }
        if let Some(condition) = &field.visible_when {
            let Some(referenced_field) = fields_before.get(condition.field.as_str()) else {
                return Err(validation(format!(
                    "field '{}' visibility must reference an earlier field",
                    field.name
                )));
            };
            validate_field_value(referenced_field, &condition.equals, false)?;
        }
        fields_before.insert(field.name.as_str(), field);
    }

    let bytes = serde_json::to_vec(spec)
        .map_err(|error| validation(format!("input spec could not be serialized: {error}")))?;
    if bytes.len() > MAX_SPEC_BYTES {
        return Err(validation(format!(
            "input spec exceeds the {MAX_SPEC_BYTES}-byte limit"
        )));
    }
    Ok(())
}

pub fn validate_field_definition(field: &InputFieldSpec) -> Result<()> {
    validate_text("field name", &field.name, MAX_NAME_CHARS, false)?;
    validate_text("field label", &field.label, MAX_LABEL_CHARS, false)?;
    validate_optional_text(
        "field description",
        field.description.as_deref(),
        MAX_DESCRIPTION_CHARS,
    )?;
    validate_optional_text(
        "field placeholder",
        field.placeholder.as_deref(),
        MAX_PLACEHOLDER_CHARS,
    )?;
    if field.name.trim() != field.name {
        return Err(validation(
            "field names must not have surrounding whitespace",
        ));
    }
    if let (Some(min), Some(max)) = (field.min, field.max) {
        if min > max {
            return Err(validation(format!(
                "field '{}' has min greater than max",
                field.name
            )));
        }
    }
    if let (Some(min), Some(max)) = (field.min_length, field.max_length) {
        if min > max {
            return Err(validation(format!(
                "field '{}' has min_length greater than max_length",
                field.name
            )));
        }
    }
    if field.max_length.is_some_and(|max| max > MAX_TEXT_CHARS) {
        return Err(validation(format!(
            "field '{}' max_length may not exceed {MAX_TEXT_CHARS}",
            field.name
        )));
    }
    if field.min_length.is_some_and(|min| min > MAX_TEXT_CHARS) {
        return Err(validation(format!(
            "field '{}' min_length may not exceed {MAX_TEXT_CHARS}",
            field.name
        )));
    }
    if field.options.len() > MAX_CHOICES {
        return Err(validation(format!(
            "field '{}' may define at most {MAX_CHOICES} choices",
            field.name
        )));
    }

    let uses_options = matches!(
        &field.field_type,
        InputFieldType::Select | InputFieldType::Radio | InputFieldType::Multiselect
    );
    if uses_options && field.options.is_empty() {
        return Err(validation(format!(
            "field '{}' requires at least one choice",
            field.name
        )));
    }
    if !uses_options && !field.options.is_empty() {
        return Err(validation(format!(
            "field '{}' does not support choices",
            field.name
        )));
    }
    let mut option_values = HashSet::with_capacity(field.options.len());
    let mut option_labels = HashSet::with_capacity(field.options.len());
    for option in &field.options {
        validate_text("choice label", &option.label, MAX_LABEL_CHARS, false)?;
        validate_text("choice value", &option.value, MAX_OPTION_VALUE_CHARS, false)?;
        validate_optional_text(
            "choice description",
            option.description.as_deref(),
            MAX_TITLE_CHARS,
        )?;
        if !option_values.insert(option.value.as_str()) {
            return Err(validation(format!(
                "field '{}' has duplicate choice value '{}'",
                field.name, option.value
            )));
        }
        if !option_labels.insert(option.label.as_str()) {
            return Err(validation(format!(
                "field '{}' has duplicate choice label '{}'",
                field.name, option.label
            )));
        }
    }

    match &field.field_type {
        InputFieldType::Text | InputFieldType::Textarea => {
            if field.min.is_some() || field.max.is_some() {
                return Err(validation(format!(
                    "field '{}' only supports min/max for number inputs",
                    field.name
                )));
            }
        }
        InputFieldType::Select | InputFieldType::Radio => {
            if field.min.is_some()
                || field.max.is_some()
                || field.min_length.is_some()
                || field.max_length.is_some()
            {
                return Err(validation(format!(
                    "field '{}' does not support numeric or length constraints",
                    field.name
                )));
            }
        }
        InputFieldType::Multiselect => {
            if field.min.is_some()
                || field.max.is_some()
                || field.min_length.is_some()
                || field.max_length.is_some()
            {
                return Err(validation(format!(
                    "field '{}' does not support numeric or length constraints",
                    field.name
                )));
            }
        }
        InputFieldType::Boolean | InputFieldType::Checkbox | InputFieldType::Date => {
            if field.min.is_some()
                || field.max.is_some()
                || field.min_length.is_some()
                || field.max_length.is_some()
            {
                return Err(validation(format!(
                    "field '{}' does not support numeric or length constraints",
                    field.name
                )));
            }
        }
        InputFieldType::Number => {
            if field.min_length.is_some() || field.max_length.is_some() {
                return Err(validation(format!(
                    "field '{}' does not support min_length/max_length",
                    field.name
                )));
            }
        }
    }
    if let Some(default) = field.default_value.as_ref() {
        validate_field_default(field, default)?;
    }
    Ok(())
}

pub fn validate_input_values(spec: &InputRequestSpec, values: &Value) -> Result<()> {
    validate_input_spec(spec)?;
    let values = values
        .as_object()
        .ok_or_else(|| validation("submitted input values must be an object"))?;

    for name in values.keys() {
        if !spec.fields.iter().any(|field| field.name == *name) {
            return Err(validation(format!("unknown input field '{name}'")));
        }
    }

    let mut visible_fields = HashMap::<&str, bool>::with_capacity(spec.fields.len());
    for field in &spec.fields {
        let visible = match &field.visible_when {
            None => true,
            Some(condition) => {
                visible_fields.get(condition.field.as_str()) == Some(&true)
                    && values.get(&condition.field) == Some(&condition.equals)
            }
        };
        if !visible {
            if values.contains_key(&field.name) {
                return Err(validation(format!(
                    "hidden field '{}' must not be submitted",
                    field.name
                )));
            }
            visible_fields.insert(field.name.as_str(), false);
            continue;
        }

        if let Some(value) = values.get(&field.name) {
            if spec.kind == InputRequestKind::Question
                && matches!(
                    field.field_type,
                    InputFieldType::Select | InputFieldType::Radio | InputFieldType::Multiselect
                )
            {
                // Plain questions retain the native card's free-text Other answer.
                if field.field_type == InputFieldType::Multiselect {
                    let selected = value
                        .as_array()
                        .ok_or_else(|| validation("question answer must be an array"))?;
                    if selected.len() > MAX_CHOICES || (field.required && selected.is_empty()) {
                        return Err(validation("invalid number of question choices"));
                    }
                    let mut distinct = HashSet::new();
                    for item in selected {
                        let text = item
                            .as_str()
                            .ok_or_else(|| validation("question choices must be strings"))?;
                        validate_text("question answer", text, MAX_TEXT_CHARS, false)?;
                        if !distinct.insert(text) {
                            return Err(validation("duplicate question answer"));
                        }
                    }
                } else {
                    let text = value
                        .as_str()
                        .ok_or_else(|| validation("question answer must be a string"))?;
                    validate_text("question answer", text, MAX_TEXT_CHARS, !field.required)?;
                }
            } else {
                validate_field_value(field, value, field.required)?;
            }
        } else if field.required {
            return Err(validation(format!("field '{}' is required", field.name)));
        }
        visible_fields.insert(field.name.as_str(), true);
    }
    Ok(())
}

fn validate_field_value(field: &InputFieldSpec, value: &Value, required: bool) -> Result<()> {
    let invalid_type = || validation(format!("field '{}' has an invalid value", field.name));
    match &field.field_type {
        InputFieldType::Text | InputFieldType::Textarea => {
            let text = value.as_str().ok_or_else(invalid_type)?;
            let length = text.chars().count();
            if length > MAX_TEXT_CHARS
                || field.min_length.is_some_and(|minimum| length < minimum)
                || field.max_length.is_some_and(|maximum| length > maximum)
                || (required && text.is_empty())
            {
                return Err(validation(format!(
                    "field '{}' must contain between {} and {} characters",
                    field.name,
                    field.min_length.unwrap_or(usize::from(required)),
                    field.max_length.unwrap_or(MAX_TEXT_CHARS)
                )));
            }
        }
        InputFieldType::Select | InputFieldType::Radio => {
            let selected = value.as_str().ok_or_else(invalid_type)?;
            ensure_option_member(field, selected)?;
        }
        InputFieldType::Multiselect => {
            let selected = value.as_array().ok_or_else(invalid_type)?;
            let mut distinct = HashSet::with_capacity(selected.len());
            for item in selected {
                let selected = item.as_str().ok_or_else(invalid_type)?;
                if !distinct.insert(selected) {
                    return Err(validation(format!(
                        "field '{}' must not contain duplicate choices",
                        field.name
                    )));
                }
                ensure_option_member(field, selected)?;
            }
            if required && selected.is_empty() {
                return Err(validation(format!(
                    "field '{}' requires at least one choice",
                    field.name
                )));
            }
        }
        InputFieldType::Boolean | InputFieldType::Checkbox => {
            let selected = value.as_bool().ok_or_else(invalid_type)?;
            if required && field.field_type == InputFieldType::Checkbox && !selected {
                return Err(validation(format!("field '{}' must be true", field.name)));
            }
        }
        InputFieldType::Number => {
            let selected = value.as_i64().ok_or_else(invalid_type)?;
            if field.min.is_some_and(|minimum| selected < minimum)
                || field.max.is_some_and(|maximum| selected > maximum)
            {
                return Err(validation(format!(
                    "field '{}' is outside its allowed number range",
                    field.name
                )));
            }
        }
        InputFieldType::Date => {
            let selected = value.as_str().ok_or_else(invalid_type)?;
            if !is_iso_date(selected) {
                return Err(validation(format!(
                    "field '{}' must be a valid date in YYYY-MM-DD format",
                    field.name
                )));
            }
        }
    }
    Ok(())
}

fn validate_field_default(field: &InputFieldSpec, value: &Value) -> Result<()> {
    match &field.field_type {
        InputFieldType::Text | InputFieldType::Textarea if value.as_str() == Some("") => Ok(()),
        InputFieldType::Multiselect if value.as_array().is_some_and(Vec::is_empty) => Ok(()),
        InputFieldType::Boolean | InputFieldType::Checkbox if value.as_bool().is_some() => Ok(()),
        _ => validate_field_value(field, value, false),
    }
}

fn ensure_option_member(field: &InputFieldSpec, selected: &str) -> Result<()> {
    if field.options.iter().any(|option| option.value == selected) {
        Ok(())
    } else {
        Err(validation(format!(
            "field '{}' must match one of the provided choices",
            field.name
        )))
    }
}

fn is_iso_date(value: &str) -> bool {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .is_ok_and(|date| date.format("%Y-%m-%d").to_string() == value)
}

fn validate_text(label: &str, value: &str, maximum: usize, allow_empty: bool) -> Result<()> {
    let length = value.chars().count();
    if (!allow_empty && (length == 0 || value.trim().is_empty())) || length > maximum {
        return Err(validation(format!(
            "{label} must contain {} to {maximum} characters",
            usize::from(!allow_empty)
        )));
    }
    Ok(())
}

fn validate_optional_text(label: &str, value: Option<&str>, maximum: usize) -> Result<()> {
    if let Some(value) = value {
        validate_text(label, value, maximum, false)?;
    }
    Ok(())
}

fn validation(message: impl Into<String>) -> AppError {
    AppError::Validation(message.into())
}

#[cfg(test)]
#[path = "input_validation_tests.rs"]
mod tests;
