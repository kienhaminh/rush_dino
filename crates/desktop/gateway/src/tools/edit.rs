//! Pure text replacement used by Desktop Space jobs and section versioning.
use serde::Deserialize;

/// One passage to replace, found by its exact text.
#[derive(Debug, Clone, Deserialize)]
pub struct EditSpec {
    #[serde(alias = "oldText")]
    pub old_text: String,
    #[serde(alias = "newText")]
    pub new_text: String,
    #[serde(default, alias = "replaceAll")]
    pub replace_all: bool,
}

/// How many places an ambiguous passage names before it stops listing them.
const MAX_PLACES: usize = 10;

/// `text` after every edit in order, all or none, and how many places changed. An error names the
/// edit that failed and never repeats the file's text.
pub fn apply_edits(
    text: &str,
    edits: &[EditSpec],
    max_bytes: usize,
) -> Result<(String, usize), String> {
    let mut text = text.to_owned();
    let mut replacements = 0usize;
    for (index, edit) in edits.iter().enumerate() {
        let number = index + 1;
        if edit.old_text.is_empty() {
            return Err(format!("Edit #{number}: old_text must not be empty"));
        }
        let matches = text.matches(&edit.old_text).count();
        if matches == 0 {
            return Err(format!("Edit #{number}: old_text not found"));
        }
        if !edit.replace_all && matches > 1 {
            let lines: Vec<String> = text
                .match_indices(&edit.old_text)
                .take(MAX_PLACES)
                .map(|(start, _)| (text[..start].matches('\n').count() + 1).to_string())
                .collect();
            let more = if matches > MAX_PLACES { ", ..." } else { "" };
            return Err(format!(
                "Edit #{number}: old_text matched {matches} times (at lines {}{more}); add surrounding context or set replace_all",
                lines.join(", ")
            ));
        }
        let growth = edit.new_text.len().saturating_sub(edit.old_text.len());
        if growth.saturating_mul(matches) > max_bytes.saturating_sub(text.len()) {
            return Err("Content exceeds write limit".to_owned());
        }
        text = text.replace(&edit.old_text, &edit.new_text);
        replacements += matches;
    }
    Ok((text, replacements))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(old: &str, new: &str, replace_all: bool) -> EditSpec {
        EditSpec {
            old_text: old.into(),
            new_text: new.into(),
            replace_all,
        }
    }

    #[test]
    fn edits_build_on_each_other_and_a_miss_changes_nothing() {
        let text = "<h1>Plan</h1>\n<p>a</p>\n<p>a</p>\n";
        let (after, count) = apply_edits(
            text,
            &[
                edit("Plan", "Roadmap", false),
                edit("<p>a</p>", "<p>b</p>", true),
            ],
            1024,
        )
        .unwrap();
        assert_eq!(after, "<h1>Roadmap</h1>\n<p>b</p>\n<p>b</p>\n");
        assert_eq!(count, 3);
        let twice = apply_edits(text, &[edit("<p>a</p>", "x", false)], 1024).unwrap_err();
        assert!(twice.contains("matched 2 times (at lines 2, 3)"), "{twice}");
        let missing = apply_edits(
            text,
            &[edit("Plan", "Roadmap", false), edit("Plan", "x", false)],
            1024,
        )
        .unwrap_err();
        assert_eq!(missing, "Edit #2: old_text not found");
        assert!(apply_edits(text, &[edit("Plan", &"x".repeat(1024), false)], 1024).is_err());
    }
}
