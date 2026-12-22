//! The grounding check before a bot sends something to other people (a Telegram post, a
//! connector action such as an email): the links, email addresses and ids in what it is about to
//! send are looked up in what the conversation has read or been given (operator and user
//! messages, the system prompt and tool results, never the bot's own words). Items found nowhere
//! hold the call once and the bot is told which ones; the same items sent again go through, so
//! the check never blocks what the operator really wants.
use std::sync::LazyLock;

use regex::Regex;
use rushdino_common::models::{Message, Role};

static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bhttps?://[^\s<>"'`\[\]{}()|\\^]+"#).unwrap());
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[a-z0-9][a-z0-9._%+-]*@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b").unwrap()
});
static UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b").unwrap()
});
/// Long numbers: phone, order and account numbers written without separators.
static LONG_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\+?\b\d{8,}\b").unwrap());

/// The most items named in one hold message.
const MAX_LISTED: usize = 8;

/// The links, email addresses, UUIDs and long numbers in `text`, each once, in order. A UUID or
/// number inside a link or address counts as part of it, not on its own.
pub fn cited_items(text: &str) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    let mut push = |item: String| {
        if !item.is_empty() && !items.contains(&item) {
            items.push(item);
        }
    };
    let mut rest = text.to_owned();
    for found in URL.find_iter(text) {
        push(trim_url(found.as_str()).to_owned());
        rest = rest.replace(found.as_str(), " ");
    }
    for found in EMAIL.find_iter(&rest.clone()) {
        push(found.as_str().to_owned());
        rest = rest.replace(found.as_str(), " ");
    }
    for found in UUID.find_iter(&rest) {
        push(found.as_str().to_owned());
    }
    for found in LONG_NUMBER.find_iter(&rest) {
        push(found.as_str().to_owned());
    }
    items
}

fn trim_url(url: &str) -> &str {
    url.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_', '~'])
}

/// What counts as a source: everything in the conversation except the bot's own text and its
/// own tool arguments, lower-cased.
pub fn evidence(history: &[Message]) -> String {
    let mut text = String::new();
    for message in history.iter().filter(|m| m.role != Role::Assistant) {
        text.push_str(&message.content);
        text.push('\n');
    }
    text.to_lowercase().replace("&amp;", "&")
}

/// Whether `item` (from [`cited_items`]) appears in `evidence` (from [`evidence`]).
pub fn is_supported(item: &str, evidence: &str) -> bool {
    let item = item.to_lowercase();
    if evidence.contains(&item) {
        return true;
    }
    if let Some(rest) = item
        .strip_prefix("https://")
        .or_else(|| item.strip_prefix("http://"))
    {
        let bare = rest.strip_prefix("www.").unwrap_or(rest);
        let bare = bare.trim_end_matches('/');
        return !bare.is_empty() && evidence.contains(bare);
    }
    if item
        .trim_start_matches('+')
        .bytes()
        .all(|b| b.is_ascii_digit())
    {
        let digits: String = evidence.chars().filter(char::is_ascii_digit).collect();
        return digits.contains(item.trim_start_matches('+'));
    }
    false
}

/// The items in `text` that appear nowhere in `evidence`.
pub fn unsupported(text: &str, evidence: &str) -> Vec<String> {
    cited_items(text)
        .into_iter()
        .filter(|item| !is_supported(item, evidence))
        .collect()
}

/// What the bot is told when a call is held.
pub fn hold_message(items: &[String]) -> String {
    let mut listed: Vec<String> = items
        .iter()
        .take(MAX_LISTED)
        .map(|item| format!("`{item}`"))
        .collect();
    if items.len() > MAX_LISTED {
        listed.push(format!("and {} more", items.len() - MAX_LISTED));
    }
    format!(
        "Not sent yet. What goes to other people is checked against what this conversation has \
         read or been given, and these were found nowhere in it: {}. Check where each one came \
         from. If they are right, make the same call again and it will be sent; otherwise fix \
         or drop them first.",
        listed.join(", ")
    )
}

#[cfg(test)]
#[path = "grounding_tests.rs"]
mod tests;
