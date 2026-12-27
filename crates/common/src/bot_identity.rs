//! Stable storage keys for bots. Slugs are selectors only at user-facing boundaries.
use crate::{chat_prompt, AppError, Result};
use sqlx::SqlitePool;

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};

pub const MAIN_INSTRUCTIONS: &str = chat_prompt!(identity.main_instructions);

/// Schema for a directory field. A blank value clears an optional label on update.
pub const NAME_OR_TITLE_PATTERN: &str = r"^$|^[^\s\u0000-\u001F\u007F-\u009F–—·|:-]+(?:(?: +|-+)[^\s\u0000-\u001F\u007F-\u009F–—·|:-]+)*$";

/// The directory stores names and titles separately. A hyphen inside a word
/// (Jean-Luc, Full-stack) is different from a name/title delimiter.
pub fn valid_display_name(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text.chars().count() <= 40
        && !text.contains(['–', '—', '·', '|', ':', '\u{2028}', '\u{2029}'])
        && !text.contains(char::is_control)
        && !text.contains(|c: char| c.is_whitespace() && c != ' ')
        && text
            .split_whitespace()
            .all(|word| !word.starts_with('-') && !word.ends_with('-'))
}

pub fn valid_team_role(text: &str) -> bool {
    valid_display_name(text)
}

pub fn humanize_agent_name(raw: &str) -> String {
    raw.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut title = first.to_uppercase().to_string();
                    title.push_str(chars.as_str());
                    title
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Separate old generated introductions from the editable text, even after a rename.
/// Leave arbitrary role descriptions and mentions of names in the body intact.
pub fn instructions_body<'a>(id: &str, display: Option<&str>, text: &'a str) -> &'a str {
    let text = text.trim();
    let text = match text.split_once('\n') {
        Some((heading, body)) if heading.trim_end() == "# Identity" => body.trim_start(),
        _ if text == "# Identity" => return "",
        _ => text,
    };
    if id == "main" && text == "You are Dino, a concise, capable local-first AI assistant." {
        // Remove the old generated name without adopting a newer installation's voice.
        return "You are a concise, capable local-first AI assistant.";
    }
    if let Some(rest) = text.strip_prefix("You are ") {
        if let Some((label, body)) = rest.split_once(", an autonomous peer bot.") {
            if !label.contains(['\n', '\r'])
                && (body.is_empty() || body.starts_with(char::is_whitespace))
            {
                return body.trim_start();
            }
        }
        let fallback;
        let name = match display.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => name,
            None => {
                fallback = humanize_agent_name(id);
                &fallback
            }
        };
        if let Some(body) = rest.strip_prefix(name).and_then(|s| s.strip_prefix('.')) {
            if body.is_empty() || body.starts_with(char::is_whitespace) {
                return body.trim_start();
            }
        }
    }
    text
}

/// Only top-level Markdown headings count. Ignore examples in code blocks, quotes and lists.
pub fn headings(
    markdown: &str,
) -> impl Iterator<Item = (HeadingLevel, &str, std::ops::Range<usize>)> {
    let mut depth = 0;
    Parser::new(markdown)
        .into_offset_iter()
        .filter_map(move |(event, range)| {
            match event {
                Event::Start(tag) => {
                    depth += 1;
                    if let (1, Tag::Heading { level, .. }) = (depth, tag) {
                        let title = markdown[range.clone()]
                            .lines()
                            .next()?
                            .trim()
                            .trim_matches('#')
                            .trim();
                        return Some((level, title, range));
                    }
                }
                Event::End(_) => depth -= 1,
                _ => {}
            }
            None
        })
}

/// The editable body stays verbatim, including any headings the operator supplied.
pub fn identity_markdown(label: &str, body: &str) -> String {
    let mut text = format!(
        concat!("# Identity\n\n", chat_prompt!(identity.intro)),
        label = label
    );
    if !body.trim().is_empty() {
        text.push_str("\n\n");
        text.push_str(body.trim());
    }
    text
}

pub async fn main_id(pool: &SqlitePool) -> Result<String> {
    sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("primary bot".into()))
}

/// UUID selectors can never fall through to a new bot's slug.
pub async fn resolve(pool: &SqlitePool, selector: &str) -> Result<String> {
    let selector = selector.trim();
    let sql = if uuid::Uuid::try_parse(selector).is_ok() {
        "SELECT id FROM bots WHERE id=? COLLATE NOCASE"
    } else {
        "SELECT id FROM bots WHERE slug=? COLLATE NOCASE"
    };
    sqlx::query_scalar(sql)
        .bind(selector)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown bot: {selector}")))
}
