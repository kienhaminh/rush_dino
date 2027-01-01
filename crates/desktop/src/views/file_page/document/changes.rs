//! What changed between two reads of a text, for the cursor of the bot that changed it.

use super::{blocks, outline};
use crate::models::cursors::{Change, ChangeVerb};
use crate::models::markdown;

/// A block of a doc, as the page marks it.
pub(super) fn block(ix: usize) -> String {
    format!("block-{ix}")
}

const LINE: &str = "line-";

/// The line a mark's key names, counted from 0.
pub(super) fn line_of(key: &str) -> Option<usize> {
    key.strip_prefix(LINE)?.parse().ok()
}

/// The first place where `new` differs from `old`.
pub(super) fn change(old: &str, new: &str, is_doc: bool) -> Option<Change> {
    if old == new {
        return None;
    }
    let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
    let line = first_difference(&lines(old), &lines(new))?;
    let mut spots = vec![format!("{LINE}{line}")];
    if !is_doc {
        return Some(Change {
            verb: ChangeVerb::Editing,
            what: Some(format!("line {}", line + 1)),
            about: String::new(),
            spots,
        });
    }
    let split = |text: &str| blocks::split_markdown_blocks(markdown::parts(text).1);
    let after = split(new);
    let mut heading = None;
    if let Some(ix) = first_difference(&split(old), &after) {
        spots.insert(0, block(ix));
        heading = after[..=ix]
            .iter()
            .rev()
            .find_map(|md| outline::heading(md));
    }
    Some(Change {
        verb: ChangeVerb::Typing,
        about: heading.clone().unwrap_or_default(),
        what: heading,
        spots,
    })
}

/// Where `new` first differs, kept inside it when only its end was cut.
fn first_difference(old: &[String], new: &[String]) -> Option<usize> {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if same == old.len() && same == new.len() {
        return None;
    }
    Some(same.min(new.len().checked_sub(1)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# Plan\n\nOne.\n\n## Costs\n\nTen.\n";

    // Failure cases: the cursor of a bot that edits one paragraph rests on another, a text cut
    // short points past its end, or a file that did not change moves a cursor.
    #[test]
    fn doc_change_finds_modified_block_and_enclosing_heading() {
        let found = change(PLAN, &PLAN.replace("Ten.", "Twelve."), true).unwrap();
        assert_eq!(found.what.as_deref(), Some("Costs"));
        assert_eq!(found.spots, [block(3), "line-6".into()]);
        assert_eq!(change(PLAN, PLAN, true), None);
    }

    #[test]
    fn text_change_finds_first_modified_line_and_clamps_truncation() {
        let found = change("a\nb\nc", "a\nB\nC", false).unwrap();
        assert_eq!(found.what.as_deref(), Some("line 2"));
        assert_eq!(found.spots, ["line-1"]);
        let cut = change("a\nb\nc", "a\nb", false).unwrap();
        assert_eq!(line_of(&cut.spots[0]), Some(1), "the last line left");
        assert_eq!(change("a", "", false), None, "nothing is left to point at");
    }
}
