//! Source revisions successfully read by this run, shared with its in-process and CLI tools, and
//! the tools that brought content written outside the workspace into it.
use rushdino_common::{rich_content, RichContent, RichContentBlock, TextFormat};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, LazyLock, Mutex},
};

/// Where outside content reached what woke a Main run, set when the run is admitted and taken
/// when it starts (in memory: a run resumed after a restart starts without it).
static OUTSIDE_SEEDS: LazyLock<Mutex<HashMap<String, Vec<String>>>> =
    LazyLock::new(Default::default);

/// Notes that the run `run_id`, not started yet, is woken by words that carry outside content
/// from `sources`.
pub(crate) fn seed_outside(run_id: &str, sources: &[String]) {
    if sources.is_empty() {
        return;
    }
    OUTSIDE_SEEDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(run_id.to_owned(), sources.to_vec());
}

#[derive(Clone, Default)]
pub struct SourceReads(Arc<Mutex<Reads>>);

#[derive(Default)]
struct Reads {
    sources: BTreeMap<String, String>,
    delivered: BTreeMap<String, String>,
    pages: BTreeMap<String, KnowledgeRead>,
    skills: BTreeMap<(String, String), SkillRead>,
    outside: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeRead {
    pub space_id: String,
    pub path: String,
    pub revision: String,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillRead {
    pub name: String,
    pub revision: String,
}

#[derive(Clone, Default)]
pub struct RunEvidence {
    pub sources: Vec<String>,
    pub knowledge_reads: Vec<KnowledgeRead>,
    pub skill_reads: Vec<SkillRead>,
}

impl SourceReads {
    /// The reads of the run `run_id` as it starts, with the outside sources it was woken with.
    pub(crate) fn for_run(run_id: &str) -> Self {
        let reads = Self::default();
        let seeded = OUTSIDE_SEEDS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id);
        for source in seeded.unwrap_or_default() {
            reads.record_outside(&source);
        }
        reads
    }

    /// Capture the evidence available at delivery, excluding earlier outputs of the same run.
    pub fn snapshot(&self) -> RunEvidence {
        let reads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        RunEvidence {
            sources: reads.sources.keys().cloned().collect(),
            knowledge_reads: reads.pages.values().cloned().collect(),
            skill_reads: reads.skills.values().cloned().collect(),
        }
    }

    pub fn record(&self, id: &str, name: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sources
            .entry(id.to_owned())
            .or_insert_with(|| name.to_owned());
    }

    pub fn record_delivered(&self, id: &str, name: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .delivered
            .insert(id.into(), name.into());
    }

    pub fn record_knowledge(
        &self,
        space_id: &str,
        path: &str,
        revision: &str,
        url: &str,
        title: &str,
    ) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pages
            .insert(
                url.to_owned(),
                KnowledgeRead {
                    space_id: space_id.into(),
                    path: path.into(),
                    revision: revision.into(),
                    url: url.into(),
                    title: title.into(),
                },
            );
    }

    pub fn record_skill(&self, name: &str, revision: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .skills
            .insert(
                (name.into(), revision.into()),
                SkillRead {
                    name: name.into(),
                    revision: revision.into(),
                },
            );
    }

    /// Notes that content written outside the workspace reached this run through `source` (a
    /// tool name, or what woke the run: a teammate's message that carried such content, an
    /// outside chat).
    pub fn record_outside(&self, source: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .outside
            .insert(source.to_owned());
    }

    /// Where content written outside the workspace reached this run from, if anywhere.
    pub fn outside(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .outside
            .iter()
            .cloned()
            .collect()
    }

    /// Append links as a separate block so a code fence or JSON answer keeps its contents.
    pub(crate) fn cite(&self, reply: &mut RichContent) -> Option<String> {
        let sources = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if (sources.sources.is_empty() && sources.pages.is_empty() && sources.delivered.is_empty())
            || crate::channel_turn::is_no_reply(&reply.fallback_text)
        {
            return None;
        }
        let mut links = Vec::new();
        for (url, name) in sources
            .sources
            .iter()
            .chain(
                sources
                    .delivered
                    .iter()
                    .filter(|(k, _)| !sources.sources.contains_key(*k)),
            )
            .map(|(id, name)| (format!("rushdino://source/{id}"), name))
            .chain(
                sources
                    .pages
                    .values()
                    .map(|page| (page.url.clone(), &page.title)),
            )
        {
            let linked = reply.blocks.iter().any(|block| match block {
                RichContentBlock::FormattedText {
                    text,
                    format: TextFormat::Markdown,
                } => rich_content::has_markdown_link(text, &url),
                RichContentBlock::LinkList { items } | RichContentBlock::LinkButtons { items } => {
                    items.iter().any(|item| item.url == url)
                }
                _ => false,
            });
            if !linked {
                links.push(rich_content::source_link(name, &url));
            }
        }
        if links.is_empty() {
            return None;
        }
        let text = links.join("\n\n");
        if !reply.fallback_text.is_empty() {
            reply.fallback_text.push_str("\n\n");
        }
        reply.fallback_text.push_str(&text);
        reply.blocks.push(RichContentBlock::FormattedText {
            text: text.clone(),
            format: TextFormat::Markdown,
        });
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_the_read_revision_once_even_with_markup_in_its_filename() {
        let reads = SourceReads::default();
        let id = "ab".repeat(32);
        let url = format!("rushdino://source/{id}");
        reads.record(&id, "FY [2] (final).md");
        reads.clone().record(&id, "FY [2] (final).md");
        let mut reply = RichContent::from_markdown("See the figures.");
        assert!(reads.cite(&mut reply).is_some());
        assert_eq!(reply.fallback_text.matches(&url).count(), 1);
        assert!(rich_content::has_markdown_link(&reply.fallback_text, &url));
        assert!(reads.cite(&mut reply).is_none());
        // A link printed inside an unfinished code block is not clickable.
        let mut code = RichContent::from_markdown(format!("```md\n[example]({url})"));
        assert!(reads.cite(&mut code).is_some());
        assert!(rich_content::has_markdown_link(&code.fallback_text, &url));
        assert!(reads
            .cite(&mut RichContent::from_markdown("[NO_REPLY]"))
            .is_none());
    }
}
