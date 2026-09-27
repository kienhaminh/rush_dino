use std::collections::BTreeSet;

use rushdino_common::{AppError, Result};

const REQUIRED: [&str; 3] = ["goal", "scope", "acceptance criteria"];

/// Level-2 sections as (lowercased heading, body lines).
pub fn sections(content: &str) -> Vec<(String, Vec<&str>)> {
    let mut out: Vec<(String, Vec<&str>)> = Vec::new();
    for line in content.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            out.push((heading.trim().to_lowercase(), Vec::new()));
        } else if let Some((_, body)) = out.last_mut() {
            body.push(line);
        }
    }
    out
}

fn section<'a>(all: &'a [(String, Vec<&'a str>)], name: &str) -> Option<&'a [&'a str]> {
    all.iter()
        .find(|(heading, _)| heading == name || heading.starts_with(&format!("{name} ")))
        .map(|(_, body)| body.as_slice())
}

fn list_item(line: &str) -> Option<&str> {
    let line = line.trim_start();
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            (digits > 0)
                .then(|| line[digits..].strip_prefix(". "))
                .flatten()
        })
}

fn ac_id(item: &str) -> Option<String> {
    let rest = item.trim_start_matches(['*', '`', '[', ' ']);
    let digits: String = rest
        .strip_prefix("AC-")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then(|| format!("AC-{digits}"))
}

/// The acceptance criteria ids of `content`, in order.
pub fn criteria(content: &str) -> Vec<String> {
    criteria_text(content)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// Each acceptance criterion as its id and full item text.
pub fn criteria_text(content: &str) -> Vec<(String, String)> {
    let all = sections(content);
    section(&all, "acceptance criteria")
        .unwrap_or_default()
        .iter()
        .filter_map(|line| list_item(line))
        .filter_map(|item| ac_id(item).map(|id| (id, item.trim().to_owned())))
        .collect()
}

/// Refuses a Spec that is not ready for approval, naming what is missing.
pub fn validate(content: &str) -> Result<Vec<String>> {
    let all = sections(content);
    let mut problems = Vec::new();
    for name in REQUIRED {
        match section(&all, name) {
            Some(body) if body.iter().any(|line| !line.trim().is_empty()) => {}
            Some(_) => problems.push(format!("section \"{name}\" is empty")),
            None => problems.push(format!("missing section \"## {}\"", capitalise(name))),
        }
    }
    let ids = criteria(content);
    if section(&all, "acceptance criteria").is_some() && ids.is_empty() {
        problems.push("acceptance criteria need list items starting with an id like AC-1".into());
    }
    let mut seen = BTreeSet::new();
    for id in &ids {
        if !seen.insert(id) {
            problems.push(format!("{id} is used twice"));
        }
    }
    if let Some(body) = section(&all, "open questions") {
        for item in body.iter().filter_map(|line| list_item(line)) {
            let closed = item.starts_with("[x]") || item.starts_with("[X]");
            if !closed {
                problems.push(format!("open question not resolved: {}", item.trim()));
            }
        }
    }
    if problems.is_empty() {
        Ok(ids)
    } else {
        Err(AppError::Validation(format!(
            "the Spec is not ready for approval: {}",
            problems.join("; ")
        )))
    }
}

fn capitalise(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}
