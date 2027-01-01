//! The `/` skill picker in the Main chat composer.

use crate::models::brain::SkillRecord;

/// Matches the server's limit in `AgentEngine::select_run_skills`.
pub const MAX_SELECTED_SKILLS: usize = 8;
const MAX_VISIBLE_SKILLS: usize = 8;

/// The `/query` ending at `cursor`: its `/` byte offset and query text.
/// Only triggers when `/` starts the message or follows whitespace, and the query has no
/// whitespace or additional `/` (so URLs like `https://...` and file paths like `/Users/...`
/// never open the picker).
pub fn skill_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let slash = before.rfind('/')?;
    let query = &before[slash + 1..];
    if query.chars().any(|c| c.is_whitespace() || c == '/') {
        return None;
    }
    let starts_word = before[..slash]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    starts_word.then_some((slash, query))
}

/// Enabled skills matching `query` that have not already been selected, prefix matches first.
pub fn matching_skills(
    skills: &[SkillRecord],
    selected: &[String],
    query: &str,
) -> Vec<SkillRecord> {
    let needle = query.trim().to_lowercase();
    let mut matches: Vec<SkillRecord> = skills
        .iter()
        .filter(|skill| {
            skill.enabled
                && !selected.iter().any(|name| name == &skill.name)
                && (needle.is_empty()
                    || skill.name.to_lowercase().contains(&needle)
                    || skill.description.to_lowercase().contains(&needle))
        })
        .cloned()
        .collect();
    matches.sort_by(|a, b| {
        let a_prefix = !needle.is_empty() && a.name.to_lowercase().starts_with(&needle);
        let b_prefix = !needle.is_empty() && b.name.to_lowercase().starts_with(&needle);
        b_prefix
            .cmp(&a_prefix)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    matches.truncate(MAX_VISIBLE_SKILLS);
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, description: &str, enabled: bool) -> SkillRecord {
        SkillRecord {
            name: name.to_owned(),
            description: description.to_owned(),
            enabled,
            ..Default::default()
        }
    }

    #[test]
    fn skill_query_triggers_only_at_word_start_without_nested_slashes() {
        assert_eq!(skill_query("/", 1), Some((0, "")));
        assert_eq!(skill_query("/dep", 4), Some((0, "dep")));
        assert_eq!(skill_query("run /fix", 8), Some((4, "fix")));
        assert_eq!(skill_query("line 1\n/sum", 11), Some((7, "sum")));

        // URLs, paths, and completed words must not open the picker.
        assert_eq!(skill_query("https://example.com", 19), None);
        assert_eq!(skill_query("foo/bar", 7), None);
        assert_eq!(skill_query("/Users/me", 9), None);
        assert_eq!(skill_query("/done next", 10), None);
    }

    #[test]
    fn matching_skills_filters_disabled_and_selected_and_prefers_prefix() {
        let list = vec![
            skill("release-notes", "Summarize deploy changes", true),
            skill("deploy", "Deploy the app", true),
            skill("disabled-deploy", "Off", false),
            skill("already", "Deploy helper", true),
        ];
        let matched = matching_skills(&list, &["already".to_owned()], "dep");
        let names: Vec<_> = matched.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["deploy", "release-notes"]);
    }
}
