//! Source revisions successfully read by this run, shared with its in-process and CLI tools, and
//! the tools that brought content written outside the workspace into it.
use rushdino_common::{rich_content, RichContent, RichContentBlock, TextFormat};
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
    pages: BTreeMap<String, String>,
    outside: BTreeSet<String>,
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

    pub fn record(&self, id: &str, name: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sources
            .entry(id.to_owned())
            .or_insert_with(|| name.to_owned());
    }

    pub fn record_knowledge(&self, url: &str, title: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pages
            .insert(url.to_owned(), title.to_owned());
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
        if (sources.sources.is_empty() && sources.pages.is_empty())
            || crate::channel_turn::is_no_reply(&reply.fallback_text)
        {
            return None;
        }
        let mut links = Vec::new();
        for (url, name) in sources
            .sources
            .iter()
            .map(|(id, name)| (format!("rushdino://source/{id}"), name))
            .chain(
                sources
                    .pages
                    .iter()
                    .map(|(url, title)| (url.clone(), title)),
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
