//! Offline retrieval tests. Fixtures contain task descriptions, never runtime metadata.
use super::{
    metadata,
    rank::{Index, Match},
};
use rushdino_providers::types::ToolDefinition;
use std::collections::BTreeSet;

fn tool(name: &str) -> ToolDefinition {
    ToolDefinition {
        name: name.into(),
        description: String::new(),
        parameters: serde_json::json!({}),
    }
}

fn evaluate(label: &str, cases: &str, expected_count: usize, expected_tools: usize) {
    let rows: Vec<_> = cases
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let (name, query) = line
                .split_once('\t')
                .expect("expected tool and English query");
            assert!(!query.is_empty() && !query.contains('\t'));
            (name, query)
        })
        .collect();
    assert_eq!(rows.len(), expected_count);
    let catalog: Vec<_> = rows
        .iter()
        .map(|r| r.0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(tool)
        .collect();
    assert_eq!(catalog.len(), expected_tools);
    let index = Index::new(&catalog);
    for (i, def) in catalog.iter().enumerate() {
        let data = metadata::lookup(&def.name).expect("curated metadata");
        for name in std::iter::once(def.name.as_str()).chain(data.aliases.iter().copied()) {
            let result = index.search(&catalog, name);
            assert_eq!(result.load(), [i], "{name}");
        }
    }
    let (mut top1, mut top3, mut loaded) = (0, 0, 0);
    let start = std::time::Instant::now();
    for (expected, query) in rows {
        let result = index.search(&catalog, query);
        let names: Vec<_> = result
            .indices
            .iter()
            .map(|&i| catalog[i].name.as_str())
            .collect();
        if names.first() == Some(&expected) {
            top1 += 1;
        } else {
            eprintln!("{query} — expected {expected}, ranked {names:?}");
        }
        if names.contains(&expected) {
            top3 += 1;
        }
        if let [i] = result.load() {
            assert_eq!(
                catalog[*i].name, expected,
                "incorrect automatic load for {query}"
            );
            loaded += 1;
        }
    }
    eprintln!(
        "{label}: {expected_count} queries, top1={top1}, top3={top3}, auto={loaded}, elapsed={:?}",
        start.elapsed()
    );
    assert!(
        loaded * 2 >= expected_count,
        "avoid abstaining on every request"
    );
    assert!(
        top1 * 100 >= 95 * expected_count && top3 * 100 >= 99 * expected_count,
        "{label} top1={top1} top3={top3} out of {expected_count}"
    );
}

#[test]
fn english_discovery_regression() {
    evaluate("development", include_str!("cases.tsv"), 105, 28);
}

#[test]
fn independent_validation() {
    evaluate("validation", include_str!("validation.tsv"), 33, 28);
}

#[test]
fn action_aliases_respect_visibility_and_exact_tool_names() {
    let catalog = [tool("video")];
    let index = Index::new(&catalog);
    for name in [
        "listen_audio",
        "transcribe_words",
        "inspect_audio",
        "review_joins",
    ] {
        assert_eq!(index.search(&catalog, name).load(), [0]);
    }
    assert_eq!(
        index.search(&catalog, "listen_audio_unknown").kind,
        Match::Miss
    );
    let absent = [tool("space")];
    assert_eq!(
        Index::new(&absent).search(&absent, "listen_audio").kind,
        Match::Miss
    );
    let exact = [tool("video"), tool("listen_audio")];
    assert_eq!(
        Index::new(&exact).search(&exact, "listen_audio").load(),
        [1]
    );
}

#[test]
fn mixed_catalog_handles_absent_and_ambiguous_names() {
    let mut catalog = [
        "web_search",
        "web_fetch",
        "space",
        "probe__read",
        "probe__write",
    ]
    .map(tool);
    catalog[3].description = "Inspect invoices from a supplier".into();
    let index = Index::new(&catalog);
    for missing in [
        "probe__delete",
        "manage_bots",
        "xyzzy",
        "the available tools",
    ] {
        assert_eq!(index.search(&catalog, missing).kind, Match::Miss);
    }
    assert_eq!(index.search(&catalog, "PROBE__read").load(), [3]);
    assert_eq!(
        index.search(&catalog, "probe__write and space").load(),
        [4, 2]
    );
    assert_eq!(index.search(&catalog, "supplier invoices").load(), [3]);
    assert_eq!(index.search(&catalog, "InTeRnEt SeArCh").load(), [0]);
    assert_eq!(index.search(&catalog, "web").kind, Match::Candidates);
    assert_eq!(index.search(&catalog, "space video editing").load(), [2]);
}
