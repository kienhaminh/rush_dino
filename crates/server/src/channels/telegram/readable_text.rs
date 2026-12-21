//! Telegram sends plain text: a ```` ```ui ```` widget becomes its title and summary, and a
//! Markdown table becomes readable records.

use std::borrow::Cow;

pub(super) fn readable(text: &str) -> Cow<'_, str> {
    let text = if text.contains("```") || text.contains("~~~") {
        Cow::Owned(widgets_as_text(text))
    } else {
        Cow::Borrowed(text)
    };
    if text.contains('|') && text.contains('\n') {
        Cow::Owned(super::table_text::render_tables(&text))
    } else {
        text
    }
}

/// The fence a line opens or closes: its character, length and info string.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let ch = trimmed
        .chars()
        .next()
        .filter(|ch| matches!(ch, '`' | '~'))?;
    let count = trimmed.chars().take_while(|c| *c == ch).count();
    (count >= 3).then(|| (ch, count, trimmed[count..].trim()))
}

fn is_widget(info: &str) -> bool {
    info.split_whitespace()
        .next()
        .is_some_and(|lang| lang.eq_ignore_ascii_case("ui") || lang.eq_ignore_ascii_case("rushui"))
}

/// A widget's title and summary; nothing when it has neither. `None` when the spec cannot be
/// read, so the fence stays as it was written.
fn widget_text(source: &str) -> Option<String> {
    let spec = rushdino_widgets::parse_yaml(source).ok()?.spec;
    let parts: Vec<String> = [spec.title, spec.summary]
        .into_iter()
        .flatten()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect();
    Some(parts.join("\n"))
}

fn widgets_as_text(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let Some((ch, count, info)) = fence(line) else {
            out.push_str(line);
            index += 1;
            continue;
        };
        let close = lines[index + 1..].iter().position(|next| {
            fence(next).is_some_and(|(c, n, rest)| c == ch && n >= count && rest.is_empty())
        });
        let Some(close) = close.map(|offset| index + 1 + offset) else {
            // An unclosed fence runs to the end, as Markdown reads it.
            lines[index..].iter().for_each(|rest| out.push_str(rest));
            break;
        };
        let source: String = lines[index + 1..close].concat();
        match is_widget(info).then(|| widget_text(&source)).flatten() {
            Some(summary) => {
                if !summary.is_empty() {
                    out.push_str(&summary);
                    out.push('\n');
                }
            }
            None => lines[index..=close]
                .iter()
                .for_each(|kept| out.push_str(kept)),
        }
        index = close + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn widgets_become_their_title_and_summary() {
        let text = "Here is the plan.\n\n```ui\ntitle: Seat plan\nsummary: 12 seats at $20, $240 a month.\nblocks:\n  - type: kpi\n    label: Cost\n    value: 240\n```\n\nAnything else?";
        assert_eq!(
            readable(text),
            "Here is the plan.\n\nSeat plan\n12 seats at $20, $240 a month.\n\nAnything else?"
        );
    }

    #[test]
    fn other_fences_and_unreadable_widgets_stay_as_written() {
        let code = "```rust\nfn main() {}\n```\n";
        assert_eq!(readable(code), code);
        let broken = "```ui\ntitle: [unclosed\n```\n";
        assert_eq!(readable(broken), broken);
        let unclosed = "```ui\ntitle: Plan\n";
        assert_eq!(readable(unclosed), unclosed);
        let nameless = "Before\n~~~rushui\nblocks: [{ type: divider }]\n~~~\nAfter";
        assert_eq!(readable(nameless), "Before\nAfter");
    }

    #[test]
    fn tables_still_become_records_after_widgets() {
        let text = "```ui\ntitle: Plan\n```\n| Name | Seats |\n| --- | --- |\n| Pro | 12 |\n";
        let out = readable(text);
        assert!(out.starts_with("Plan\n"), "{out}");
        assert!(out.contains("Name: Pro"), "{out}");
    }
}
