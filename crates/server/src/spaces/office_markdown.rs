//! A bot's page body, written in Markdown, turned into Office blocks.
//! Rules: docs/features/office.md (Bots write Markdown).

use std::collections::BTreeMap;

use uuid::Uuid;

use super::{Block, BlockKind, TableBlock, TableColumn, TableRow, TableView, MAX_BLOCKS};

fn block(kind: BlockKind, text: String) -> Block {
    Block {
        id: Uuid::new_v4().to_string(),
        kind,
        text,
        checked: false,
        table: None,
    }
}

fn heading(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    let level = line.len() - rest.len();
    ((1..=6).contains(&level) && (rest.is_empty() || rest.starts_with(' '))).then(|| rest.trim())
}

fn todo(line: &str) -> Option<(bool, &str)> {
    let rest = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))?;
    let (checked, text) = if let Some(text) = rest.strip_prefix("[ ]") {
        (false, text)
    } else if let Some(text) = rest
        .strip_prefix("[x]")
        .or_else(|| rest.strip_prefix("[X]"))
    {
        (true, text)
    } else {
        return None;
    };
    Some((checked, text.trim()))
}

fn table_cells(line: &str) -> Option<Vec<String>> {
    let inner = line.trim().strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    Some(
        inner
            .split('|')
            .map(|cell| cell.trim().to_owned())
            .collect(),
    )
}

fn is_table_rule(line: &str) -> bool {
    table_cells(line).is_some_and(|cells| {
        cells.iter().all(|cell| {
            let dashes = cell.trim_matches(':');
            !dashes.is_empty() && dashes.chars().all(|c| c == '-')
        })
    })
}

/// A row with more cells than the header widens the table, so no cell is dropped; the column
/// limit applies to the result.
fn table(header: Vec<String>, body: &[&str]) -> Block {
    let width = body
        .iter()
        .filter_map(|line| table_cells(line))
        .map(|cells| cells.len())
        .chain([header.len()])
        .max()
        .unwrap_or_default();
    let mut names = header.into_iter();
    let columns: Vec<TableColumn> = (0..width)
        .map(|i| TableColumn {
            id: format!("c{}", i + 1),
            name: names.next().unwrap_or_default(),
        })
        .collect();
    let rows = body
        .iter()
        .enumerate()
        .map(|(i, line)| TableRow {
            id: format!("r{}", i + 1),
            cells: table_cells(line)
                .unwrap_or_default()
                .into_iter()
                .zip(&columns)
                .filter(|(text, _)| !text.is_empty())
                .map(|(text, column)| (column.id.clone(), text))
                .collect::<BTreeMap<_, _>>(),
        })
        .collect();
    Block {
        table: Some(TableBlock {
            name: String::new(),
            columns,
            rows,
            view: TableView::Table,
            group_by: None,
        }),
        ..block(BlockKind::Table, String::new())
    }
}

/// Headings, to-dos, callouts and pipe tables become their blocks; every other paragraph (lines
/// up to a blank line, a fenced code block whole) becomes a text block as written. Stops one
/// block past the page limit, so an oversized body is refused without being built in full.
pub(super) fn to_blocks(markdown: &str) -> Vec<Block> {
    let lines: Vec<&str> = markdown.lines().map(str::trim_end).collect();
    let mut blocks = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let flush = |paragraph: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(block(BlockKind::Paragraph, paragraph.join("\n")));
            paragraph.clear();
        }
    };
    let mut i = 0;
    while i < lines.len() && blocks.len() <= MAX_BLOCKS {
        let line = lines[i];
        let bare = line.trim_start();
        if bare.starts_with("```") {
            flush(&mut paragraph, &mut blocks);
            let start = i;
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                i += 1;
            }
            let end = (i + 1).min(lines.len());
            blocks.push(block(BlockKind::Paragraph, lines[start..end].join("\n")));
            i = end;
            continue;
        }
        if bare.is_empty() {
            flush(&mut paragraph, &mut blocks);
        } else if let Some(text) = heading(bare) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(block(BlockKind::Heading, text.to_owned()));
        } else if let Some((checked, text)) = todo(bare) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block {
                checked,
                ..block(BlockKind::Todo, text.to_owned())
            });
        } else if let Some(text) = bare.strip_prefix('>') {
            flush(&mut paragraph, &mut blocks);
            let text = text.strip_prefix(' ').unwrap_or(text);
            match blocks.last_mut() {
                Some(last)
                    if last.kind == BlockKind::Callout
                        && i > 0
                        && lines[i - 1].trim_start().starts_with('>') =>
                {
                    last.text.push('\n');
                    last.text.push_str(text);
                }
                _ => blocks.push(block(BlockKind::Callout, text.to_owned())),
            }
        } else if let (Some(header), true) = (
            table_cells(bare),
            lines.get(i + 1).is_some_and(|next| is_table_rule(next)),
        ) {
            flush(&mut paragraph, &mut blocks);
            let start = i + 2;
            let mut end = start;
            while end < lines.len() && lines[end].trim_start().starts_with('|') {
                end += 1;
            }
            blocks.push(table(header, &lines[start..end]));
            i = end;
            continue;
        } else {
            paragraph.push(line);
        }
        i += 1;
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}
