//! Which paragraphs and table rows of the file the lines of its text are.

use std::ops::Range;

use roxmltree::Node;

use super::{
    At, File, Said,
    lines::{Line, Mark, cells, is_row, lines_of, mark_of},
    strand::Strand,
};
use crate::{
    package::{child, value},
    word::held,
};

/// Lines that are one thing in the file.
pub(super) enum Block {
    /// Paragraphs. Usually one, of one line; a line with what stands above every page has all of
    /// that part's.
    Words(Words),
    Row(Row),
}

pub(super) struct Words {
    pub paragraphs: Vec<At>,
    pub lines: Range<usize>,
    /// What stands before its first text and is no text in the file.
    pub prefix: Range<usize>,
    pub mark: Mark,
}

#[derive(Clone)]
pub(super) struct Row {
    pub table: At,
    pub row: At,
    /// Its place in the table.
    pub at: usize,
    /// How many cells its line has, which is as many as the widest row.
    pub width: usize,
    /// For each column its cell, unless one before it is wider.
    pub columns: Vec<Option<At>>,
}

pub(super) struct Map {
    pub lines: Vec<Line>,
    /// The block of each line. Without one, it is no text of these parts, such as a chart.
    pub of_line: Vec<Option<usize>>,
    pub blocks: Vec<Block>,
}

impl Map {
    pub(crate) fn new(file: &File, said: &Said) -> Self {
        let lines = lines_of(&said.text);
        let mut map = Self {
            of_line: vec![None; lines.len()],
            lines,
            blocks: Vec::new(),
        };
        let mut at = 0;
        while at < map.lines.len() {
            if map.lines[at].heads {
                let rest = &map.lines[at + 1..];
                let ends = |line: &Line| line.heads || !is_row(&said.text[line.at.clone()]);
                let end = rest.iter().position(ends).unwrap_or(rest.len());
                let end = at + 1 + end;
                map.table(file, said, at..end);
                at = end;
            } else {
                map.words(file, said, at);
                at += 1;
            }
        }
        map
    }

    fn table(&mut self, file: &File, said: &Said, lines: Range<usize>) {
        let whole = self.lines[lines.start].at.start..self.lines[lines.end - 1].at.end;
        let Some(first) = said.spans_in(&whole).first() else {
            return;
        };
        // One cell is a frame around a text, which may be a table.
        let is_table = |node: &Node| {
            node.tag_name().name() == "tbl" && rows(*node).map(|row| columns(row).len()).ne([1])
        };
        let tables = file.node(first.node).ancestors().filter(is_table);
        let Some(table) = tables.last() else { return };
        let rows: Vec<_> = rows(table).collect();
        if rows.len() != lines.len() {
            return;
        }
        for (at, (line, row)) in lines.zip(rows).enumerate() {
            let columns = columns(row);
            let columns = columns.into_iter();
            let part = first.node.0;
            self.of_line[line] = Some(self.blocks.len());
            self.blocks.push(Block::Row(Row {
                table: (part, table.id()),
                row: (part, row.id()),
                at,
                width: cells(&said.text[self.lines[line].at.clone()]).len(),
                columns: columns.map(|cell| Some((part, cell?.id()))).collect(),
            }));
        }
    }

    fn words(&mut self, file: &File, said: &Said, line: usize) {
        let at = &self.lines[line].at;
        let mut paragraphs: Vec<At> = Vec::new();
        for span in said.spans_in(at) {
            if let Some(paragraph) = file.around(span.node, "p")
                && !paragraphs.contains(&paragraph)
            {
                paragraphs.push(paragraph);
            }
        }
        let (Some(first), Some(span)) = (paragraphs.first(), said.spans_in(at).first()) else {
            return;
        };
        if let Some(Block::Words(last)) = self.blocks.last_mut()
            && last.lines.end == line
            && last.paragraphs.last() == Some(first)
        {
            last.lines.end += 1;
            last.paragraphs.extend(paragraphs.drain(1..));
            self.of_line[line] = Some(self.blocks.len() - 1);
            return;
        }
        let mut prefix = at.start..span.at.start.max(at.start);
        let before = &said.text[prefix.clone()];
        let (_, left) = Strand::softs(file, *first, None, Some(span.node), before, false);
        if left.is_empty() {
            prefix.end = prefix.start;
        }
        let before = &said.text[prefix.clone()];
        let mark = match before.trim_start().chars().next() {
            // A header, a note or its speaker.
            None | Some('[') => Mark::None,
            Some(_) => match mark_of(before).0 {
                Mark::None => {
                    let within = before.len() - before.trim_start().len();
                    Mark::Item(within / 2, true)
                }
                mark => mark,
            },
        };
        self.of_line[line] = Some(self.blocks.len());
        self.blocks.push(Block::Words(Words {
            paragraphs,
            lines: line..line + 1,
            prefix,
            mark,
        }));
    }

    pub(crate) fn block(&self, line: Option<usize>) -> Option<&Block> {
        self.of_line[line?].map(|block| &self.blocks[block])
    }

    pub(crate) fn row(&self, line: Option<usize>) -> Option<&Row> {
        match self.block(line)? {
            Block::Row(row) => Some(row),
            Block::Words(_) => None,
        }
    }

    /// The paragraphs that are no label or note, the nearest to a line first.
    pub(crate) fn nearest(&self, line: usize) -> impl Iterator<Item = &Words> {
        let words = self.blocks.iter().filter_map(|block| match block {
            Block::Words(words) => Some(words),
            Block::Row(_) => None,
        });
        let mut found: Vec<_> = words.collect();
        found.sort_by_key(|words| words.lines.start.abs_diff(line));
        found.into_iter()
    }
}

/// The rows of a table that are read.
pub(super) fn rows<'a>(table: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    let is_deleted =
        |row: &Node| child(*row, "trPr").is_some_and(|look| child(look, "del").is_some());
    held(table, "tr")
        .into_iter()
        .filter(move |row| !is_deleted(row))
}

/// The cells of a row, each where it begins.
pub(super) fn columns<'a>(row: Node<'a, 'a>) -> Vec<Option<Node<'a, 'a>>> {
    let number = |look: Option<Node>, name: &str| {
        look.and_then(|look| value(child(look, name)?, "val")?.parse::<usize>().ok())
            .unwrap_or(0)
            .min(64)
    };
    let mut columns = vec![None; number(child(row, "trPr"), "gridBefore")];
    for cell in held(row, "tc") {
        columns.push(Some(cell));
        // In a presentation, the rest of a wide cell are cells too.
        let more = number(child(cell, "tcPr"), "gridSpan").saturating_sub(1);
        columns.extend(std::iter::repeat_n(None, more));
    }
    columns
}
