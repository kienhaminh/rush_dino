//! From two texts to the places in the file where they differ.

use std::{collections::HashMap, ops::Range};

use roxmltree::{Document, Node};
use similar::{capture_diff_slices, Algorithm, DiffTag};

use super::{
    lines::{cells, is_row, key, lines_of, mark_of, same_mark, Line, Mark, NOTES},
    look::{self, Cells, Look},
    map::{Block, Map, Row, Words},
    out::Out,
    short,
    strand::{likeness, Strand},
    At, File, Said, Splices,
};
use crate::package::{child, value};

/// Above this many pairs of lines they are taken in their order, whatever they say.
const MOST_PAIRS: usize = 40_000;

/// A line of the old text and the one of the new text it becomes. Without the first it is new,
/// without the second it goes.
type Step = (Option<usize>, Option<usize>);

pub(super) fn follow(
    file: &File,
    said: &Said,
    after: &str,
    styles: Option<&Document>,
) -> Result<Vec<Splices>, String> {
    let map = Map::new(file, said);
    let new = lines_of(after);
    let mut follow = Follow {
        file,
        said,
        after,
        styles,
        out: Out::new(file),
        steps: Vec::new(),
        becomes: vec![None; map.lines.len()],
        map: &map,
        new,
    };
    follow.pair();
    let added = follow.added();
    follow.change()?;
    for (lines, at) in added {
        follow.add(lines, at)?;
    }
    Ok(follow.out.finish())
}

struct Follow<'a> {
    file: &'a File<'a>,
    said: &'a Said,
    map: &'a Map,
    after: &'a str,
    new: Vec<Line>,
    styles: Option<&'a Document<'a>>,
    steps: Vec<Step>,
    /// What each line of the old text becomes.
    becomes: Vec<Option<usize>>,
    out: Out<'a>,
}

impl<'a> Follow<'a> {
    fn old_line(&self, line: usize) -> &'a str {
        &self.said.text[self.map.lines[line].at.clone()]
    }

    fn new_line(&self, line: usize) -> &'a str {
        &self.after[self.new[line].at.clone()]
    }

    fn pair(&mut self) {
        let old: Vec<_> = (0..self.map.lines.len())
            .map(|at| key(self.old_line(at)))
            .collect();
        let new: Vec<_> = (0..self.new.len())
            .map(|at| key(self.new_line(at)))
            .collect();
        for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
            let (tag, a, b) = op.as_tag_tuple();
            if tag == DiffTag::Equal {
                self.steps.extend(a.zip(b).map(|(a, b)| (Some(a), Some(b))));
                continue;
            }
            let (mut from, mut to) = (a.start, b.start);
            for (old, new) in self
                .pairs(a.clone(), b.clone())
                .into_iter()
                .chain([(a.end, b.end)])
            {
                self.steps.extend((from..old).map(|old| (Some(old), None)));
                self.steps.extend((to..new).map(|new| (None, Some(new))));
                if old < a.end {
                    self.steps.push((Some(old), Some(new)));
                }
                (from, to) = (old + 1, new + 1);
            }
        }
        for (old, new) in &self.steps {
            if let Some(old) = old {
                self.becomes[*old] = *new;
            }
        }
    }

    /// Whether the old line can be changed into the new one where it is.
    fn fits(&self, old: usize, new: usize) -> bool {
        let line = self.new_line(new);
        match self.map.block(Some(old)) {
            Some(Block::Row(row)) => is_row(line) && cells(line).len() == row.width,
            Some(Block::Words(_)) => is_row(line) == is_row(self.old_line(old)),
            None => false,
        }
    }

    /// Which lines of the two become each other: those most alike, in their order.
    fn pairs(&self, old: Range<usize>, new: Range<usize>) -> Vec<(usize, usize)> {
        let wide = new.len() + 1;
        let is_long = old.len() * new.len() > MOST_PAIRS;
        let mut best = vec![0.0_f32; (old.len() + 1) * wide];
        let mut worth = vec![0.0_f32; best.len()];
        if is_long {
            let pairs = old.zip(new).filter(|(old, new)| self.fits(*old, *new));
            return pairs.collect();
        }
        for a in (0..old.len()).rev() {
            for b in (0..new.len()).rev() {
                let (from, to) = (old.start + a, new.start + b);
                let at = a * wide + b;
                if self.fits(from, to) {
                    let (from, to) = (self.old_line(from), self.new_line(to));
                    let same = mark_of(from).0 == mark_of(to).0;
                    worth[at] = 0.3 + likeness(from, to) + if same { 0.2 } else { 0.0 };
                }
                let both = worth[at] + best[at + wide + 1];
                best[at] = both.max(best[at + 1]).max(best[at + wide]);
            }
        }
        let mut pairs = Vec::new();
        let (mut a, mut b) = (0, 0);
        while a < old.len() && b < new.len() {
            let at = a * wide + b;
            if worth[at] > 0.0 && best[at] <= worth[at] + best[at + wide + 1] {
                pairs.push((old.start + a, new.start + b));
                (a, b) = (a + 1, b + 1);
            } else if best[at] <= best[at + wide] {
                a += 1;
            } else {
                b += 1;
            }
        }
        pairs
    }

    /// The new lines that are in no paragraph of the file, with the old lines before and after
    /// them.
    fn added(&self) -> Vec<(Vec<usize>, [Option<usize>; 2])> {
        let mut found: Vec<(Vec<usize>, [Option<usize>; 2])> = Vec::new();
        let mut before = None;
        for (at, step) in self.steps.iter().enumerate() {
            match *step {
                (Some(old), _) => before = Some(old),
                (None, Some(new)) => {
                    let after = self.steps[at..].iter().find_map(|step| step.0);
                    let place = [before, after];
                    if self.is_within(place) {
                        continue;
                    }
                    match found.last_mut().filter(|last| last.1 == place) {
                        Some(last) => last.0.push(new),
                        None => found.push((vec![new], place)),
                    }
                }
                (None, None) => {}
            }
        }
        found
    }

    /// Whether both lines are of one paragraph.
    fn is_within(&self, [before, after]: [Option<usize>; 2]) -> bool {
        let (Some(before), Some(after)) = (before, after) else {
            return false;
        };
        let block = self.map.of_line[before];
        block.is_some() && block == self.map.of_line[after]
    }

    /// Changes and removes what the old text has.
    fn change(&mut self) -> Result<(), String> {
        for (at, line) in self.map.lines.iter().enumerate() {
            let stays = self.becomes[at].map(|new| self.new_line(new));
            let old = &self.said.text[line.at.clone()];
            let is_same = stays.map_or(old == NOTES, |new| key(new) == key(old));
            if self.map.of_line[at].is_none() && !is_same {
                return Err(format!(
                    "This line says what a chart, a picture or a slide is and cannot be changed \
                     as text: {}",
                    short(old)
                ));
            }
        }
        // The changes inside one paragraph, line by line, with the new lines among them.
        let mut inside: HashMap<usize, Vec<Step>> = HashMap::new();
        let mut before = None;
        for (at, step) in self.steps.iter().enumerate() {
            before = step.0.or(before);
            let after = self.steps[at..].iter().find_map(|step| step.0);
            let block = match step.0 {
                Some(old) => self.map.of_line[old],
                None if self.is_within([before, after]) => self.map.of_line[before.unwrap_or(0)],
                None => None,
            };
            if let Some(block) = block {
                inside.entry(block).or_default().push(*step);
            }
        }
        self.blocks(&inside)
    }

    fn blocks(&mut self, inside: &HashMap<usize, Vec<Step>>) -> Result<(), String> {
        let map = self.map;
        let mut rows_left: HashMap<At, usize> = HashMap::new();
        for (at, block) in map.blocks.iter().enumerate() {
            if let Block::Row(row) = block {
                let stays = inside[&at][0].1.is_some();
                *rows_left.entry(row.table).or_default() += usize::from(stays);
            }
        }
        for (at, block) in map.blocks.iter().enumerate() {
            let steps = &inside[&at];
            let is_gone = steps.iter().all(|step| step.1.is_none());
            match block {
                Block::Row(row) if is_gone && rows_left[&row.table] == 0 => {
                    if self.file.is_word() {
                        self.out.remove(row.table);
                    } else {
                        let frame = self.file.around(row.table, "graphicFrame");
                        self.out.remove(frame.unwrap_or(row.table));
                    }
                }
                Block::Row(row) if is_gone => {
                    if !self.file.is_word() && look::is_merged(self.file, row) {
                        return Err(
                            "This row shares a cell with the one beside it, so it cannot \
                                    go alone"
                                .into(),
                        );
                    }
                    self.out.remove(row.row);
                }
                Block::Row(row) => {
                    let line = steps[0].0.unwrap_or_default();
                    let new = steps[0].1.map_or("", |new| self.new_line(new));
                    self.change_row(row, line, new)?;
                }
                Block::Words(words) if is_gone => self.remove_words(words)?,
                Block::Words(words) => self.change_words(words, steps)?,
            }
        }
        Ok(())
    }

    fn change_row(&mut self, row: &Row, line: usize, new: &str) -> Result<(), String> {
        let start = self.map.lines[line].at.start;
        let old = self.old_line(line);
        for (column, (from, to)) in cells(old).into_iter().zip(cells(new)).enumerate() {
            let to = &new[to];
            if old[from.clone()] == *to {
                continue;
            }
            let cell = row.columns.get(column).copied().flatten().ok_or_else(|| {
                format!(
                    "Cell {} is part of the one before it, in the row {}",
                    column + 1,
                    short(old)
                )
            })?;
            let at = start + from.start..start + from.end;
            let mut strand = Strand::new(self.file, self.said, at, true);
            strand.change(&self.said.text, to)?;
            let first = self.file.node(cell).descendants();
            let mut first = first.filter(|node| node.tag_name().name() == "p");
            let first = first.next().ok_or("This cell has no place for a text")?;
            strand.write(
                self.file,
                &self.said.text,
                (cell.0, first.id()),
                &mut self.out,
            )?;
        }
        Ok(())
    }

    fn remove_words(&mut self, words: &Words) -> Result<(), String> {
        let map = self.map;
        for paragraph in &words.paragraphs {
            let range = self.file.node(*paragraph).range();
            let stays = self.said.spans.iter().any(|span| {
                let line = map
                    .lines
                    .partition_point(|line| line.at.end <= span.at.start);
                span.node.0 == paragraph.0
                    && range.contains(&self.file.node(span.node).range().start)
                    && self.becomes.get(line).copied().flatten().is_some()
            });
            if stays {
                // A box that is held here stays.
                let at = words.prefix.end..map.lines[words.lines.end - 1].at.end;
                let mut strand = Strand::new(self.file, self.said, at, false);
                strand.change(&self.said.text, "")?;
                strand.write(self.file, &self.said.text, *paragraph, &mut self.out)?;
            } else {
                self.out.remove_paragraph(*paragraph)?;
            }
        }
        Ok(())
    }

    fn change_words(&mut self, words: &Words, steps: &[Step]) -> Result<(), String> {
        let (map, text) = (self.map, &self.said.text);
        let mut new = String::new();
        let mut last: Option<usize> = None;
        for (old, line) in steps {
            let Some(line) = line else { continue };
            let line = self.new_line(*line);
            let line = match old {
                Some(old) if key(&text[map.lines[*old].at.clone()]) == key(line) => {
                    &text[map.lines[*old].at.clone()]
                }
                _ => line,
            };
            if !new.is_empty() {
                // Between two lines that were there it stays as it was.
                let gap = match (last, old) {
                    (Some(last), Some(old)) if last + 1 == *old => {
                        &text[map.lines[last].at.end..map.lines[*old].at.start]
                    }
                    _ => "\n",
                };
                new.push_str(gap);
            }
            last = *old;
            new.push_str(line);
        }
        let at = words.lines.clone();
        let old = &text[map.lines[at.start].at.start..map.lines[at.end - 1].at.end];
        if new == old {
            return Ok(());
        }
        let prefix = &text[words.prefix.clone()];
        let (mark, begin) = mark_of(&new);
        let body = if let Some(begin) = same_mark(prefix, &new) {
            let is_plain = prefix.is_empty() && mark != Mark::None && mark != mark_of(old).0;
            (!is_plain).then(|| new[begin..].to_owned())
        } else if prefix.trim_start().starts_with('[') {
            return Err(format!("This line has to begin with {}", prefix.trim()));
        } else {
            (mark == words.mark).then(|| new[begin..].to_owned())
        };
        let body = match body {
            Some(body) => body,
            None => {
                let near = [Some(at.start), None];
                let (look, body) = self.look_of(&new, near, words.paragraphs[0]);
                self.out.set_look(words.paragraphs[0], &look);
                body
            }
        };
        let range = words.prefix.end..map.lines[at.end - 1].at.end;
        let mut strand = Strand::new(self.file, self.said, range, false);
        strand.change(text, &body)?;
        strand.write(self.file, text, words.paragraphs[0], &mut self.out)
    }

    /// How a new line looks in the file, and what of it is text. `beside` is the paragraph it
    /// is next to.
    fn look_of(&self, line: &str, near: [Option<usize>; 2], beside: At) -> (Look, String) {
        let (file, map) = (self.file, self.map);
        let at = near[0].or(near[1]).unwrap_or(0);
        let prefix = |words: &Words| &self.said.text[words.prefix.clone()];
        let here = file.node(beside).parent().map(|parent| parent.id());
        let is_here = |words: &Words| {
            let parent = file.node(words.paragraphs[0]).parent();
            words.paragraphs[0].0 == beside.0 && parent.map(|parent| parent.id()) == here
        };
        let of_part = || {
            map.nearest(at)
                .filter(|words| words.paragraphs[0].0 == beside.0)
        };
        let look = |words: &Words| Look::of(file, words.paragraphs[0]);
        let w = file.prefix(beside);
        let (mark, begin) = mark_of(line);
        if !file.is_word() {
            let (level, begin) = match mark {
                Mark::Item(level, false) => (level + 1, begin),
                _ => (0, 0),
            };
            let of_level = |words: &&Words| match words.mark {
                Mark::Item(own, _) => own + 1 == level,
                _ => level == 0,
            };
            let source = of_part().filter(|words| is_here(words)).find(of_level);
            let look = match source {
                Some(words) => look(words),
                None => Look::of(file, beside).at_level(file, w, level),
            };
            return (look, line[begin..].to_owned());
        }
        // A list beside it that counts goes on.
        let counted = of_part()
            .take_while(|words| words.lines.start.abs_diff(at) <= 2)
            .filter(|words| matches!(words.mark, Mark::Item(_, true)))
            .filter_map(|words| {
                let begin = same_mark(prefix(words).trim_start(), line.trim_start())?;
                let within = line.len() - line.trim_start().len();
                Some((words, within, within + begin))
            })
            .min_by_key(|(words, within, _)| words.mark != Mark::Item(within / 2, true));
        if let Some((words, within, begin)) = counted {
            let look = look(words).at_level(file, w, within / 2);
            return (look, line[begin..].to_owned());
        }
        let plain = || {
            let plain =
                of_part().filter(|words| words.mark == Mark::None && words.prefix.is_empty());
            let source = plain.min_by_key(|words| !is_here(words));
            source.map(look).unwrap_or_default()
        };
        match mark {
            Mark::Heading(level) => {
                let body = &line[begin..];
                match of_part().find(|words| words.mark == mark) {
                    Some(words) => {
                        let count = prefix(words).trim_start_matches(['#', ' ']);
                        let counted = same_mark(count, body).unwrap_or(0);
                        (look(words), body[counted..].to_owned())
                    }
                    None => (Look::heading(self.styles, w, level), body.to_owned()),
                }
            }
            Mark::Item(level, false) => {
                let bullets = of_part().filter(|words| matches!(words.mark, Mark::Item(_, false)));
                match bullets.min_by_key(|words| words.mark != mark) {
                    Some(words) => {
                        let look = look(words).at_level(file, w, level);
                        (look, line[begin..].to_owned())
                    }
                    None => (plain(), format!("• {}", &line[begin..])),
                }
            }
            _ => (plain(), line.trim_start().to_owned()),
        }
    }

    /// Puts new lines where they belong: rows into their table, the others beside what is there.
    fn add(&mut self, lines: Vec<usize>, near: [Option<usize>; 2]) -> Result<(), String> {
        let mut beside: Vec<Vec<usize>> = Vec::new();
        let mut rows: Vec<(At, bool, String)> = Vec::new();
        for line in lines {
            let Some(table) = self.table_of(line) else {
                beside.push(vec![line]);
                continue;
            };
            match self.beside_row(line, &table) {
                Some((at, is_after)) => {
                    let new = self.row_like(at, is_after, line)?;
                    let at = self.map.row(Some(at)).expect("is a row").row;
                    match rows
                        .last_mut()
                        .filter(|last| (last.0, last.1) == (at, is_after))
                    {
                        Some(last) => last.2.push_str(&new),
                        None => rows.push((at, is_after, new)),
                    }
                }
                None => match beside.last_mut().filter(|last| table.contains(&last[0])) {
                    Some(last) => last.push(line),
                    None => beside.push(vec![line]),
                },
            }
        }
        for (at, is_after, new) in rows {
            self.out.insert(at, is_after, &new);
        }
        if beside.is_empty() {
            return Ok(());
        }
        self.add_beside(&beside, near)
    }

    /// The lines of the new text that are one table with this one.
    fn table_of(&self, line: usize) -> Option<Range<usize>> {
        let mut start = Some(line).filter(|line| is_row(self.new_line(*line)))?;
        while !self.new[start].heads {
            start = start
                .checked_sub(1)
                .filter(|at| is_row(self.new_line(*at)))?;
        }
        let rest = &self.new[start + 1..];
        let ends = |line: &Line| line.heads || !is_row(&self.after[line.at.clone()]);
        let end = rest.iter().position(ends).unwrap_or(rest.len());
        Some(start..start + 1 + end)
    }

    /// The row of the file next to a new one: the one before it if there is one.
    fn beside_row(&self, line: usize, table: &Range<usize>) -> Option<(usize, bool)> {
        let is_row = |old: &usize| self.map.row(Some(*old)).is_some();
        let mut old = (0..self.becomes.len()).filter(|old| {
            self.becomes[*old].is_some_and(|new| table.contains(&new)) && is_row(old)
        });
        let mut before = None;
        let after = old.find(|old| {
            let is_after = self.becomes[*old] > Some(line);
            if !is_after {
                before = Some(*old);
            }
            is_after
        });
        before
            .map(|old| (old, true))
            .or(after.map(|old| (old, false)))
    }

    fn row_like(&self, beside: usize, is_after: bool, line: usize) -> Result<String, String> {
        let row = self.map.row(Some(beside)).expect("is a row");
        let text = self.new_line(line);
        let cells: Cells = cells(text)
            .into_iter()
            .map(|at| in_cell(&text[at]))
            .collect();
        if cells.len() != row.width {
            return Err(format!(
                "The table has {} columns, and this row {}: {}",
                row.width,
                cells.len(),
                short(text)
            ));
        }
        let rows: Vec<_> = self.rows_of(row.table).collect();
        let source = rows.iter().min_by_key(|other| {
            let is_whole = other.columns.iter().all(Option::is_some);
            (!is_whole, other.at == 0, other.at.abs_diff(row.at))
        });
        let next = row.at + usize::from(is_after);
        let next = rows.iter().find(|other| other.at == next).copied();
        look::row(self.file, source.unwrap_or(&row), next, &cells)
    }

    fn rows_of(&self, table: At) -> impl Iterator<Item = &Row> {
        self.map.blocks.iter().filter_map(move |block| match block {
            Block::Row(row) if row.table == table => Some(row),
            _ => None,
        })
    }

    /// Adds paragraphs and tables, each table as the lines of its rows.
    fn add_beside(&mut self, new: &[Vec<usize>], near: [Option<usize>; 2]) -> Result<(), String> {
        let first = short(self.new_line(new[0][0]));
        let is_table = |lines: &Vec<usize>| self.table_of(lines[0]).is_some();
        if !self.file.is_word() && new.iter().any(is_table) {
            return Err(format!(
                "A table can be changed on a slide but not added: {first}"
            ));
        }
        let Some((at, is_after)) = self.place(near) else {
            return self.add_to_empty(new, near).ok_or_else(|| {
                format!("There is no text beside this line that it could go with: {first}")
            })?;
        };
        let node = self.file.node(at);
        let sibling = if is_after {
            node.next_sibling_element()
        } else {
            Some(node)
        };
        let follows = sibling.is_some_and(|next| next.tag_name().name() == "p");
        let w = self.file.prefix(at);
        let mut out = String::new();
        let mut last_is_table =
            is_after && node.tag_name().name() == "tbl" && !self.out.is_gone(at);
        for (index, lines) in new.iter().enumerate() {
            if !is_table(lines) {
                let line = self.new_line(lines[0]);
                let (look, text) = self.look_of(line, near, at);
                out.push_str(&look.paragraph(self.file, w, &text));
                last_is_table = false;
                continue;
            }
            if last_is_table {
                // Word makes one table of two that touch.
                out.push_str(&format!("<{w}p/>"));
            }
            out.push_str(&self.new_table(w, at.0, lines, near));
            last_is_table = true;
            if index + 1 == new.len() && !follows {
                out.push_str(&format!("<{w}p/>"));
            }
        }
        self.out.insert(at, is_after, &out);
        Ok(())
    }

    fn new_table(&self, w: &str, part: usize, lines: &[usize], near: [Option<usize>; 2]) -> String {
        let at = near[0].or(near[1]).unwrap_or(0);
        let rows = self.map.of_line.iter().enumerate().filter_map(|(line, _)| {
            let row = self.map.row(Some(line)).filter(|row| row.table.0 == part)?;
            Some((line, row))
        });
        let nearest = rows.min_by_key(|(line, _)| line.abs_diff(at));
        let like = nearest.and_then(|(_, row)| {
            let mut all = self.rows_of(row.table);
            let head = all.next()?;
            Some([head, all.next().unwrap_or(head)])
        });
        let rows: Vec<Cells> = lines
            .iter()
            .map(|line| {
                let text = self.new_line(*line);
                cells(text)
                    .into_iter()
                    .map(|at| in_cell(&text[at]))
                    .collect()
            })
            .collect();
        look::table(self.file, w, like, &rows)
    }

    /// Where a line between these two goes: the element it is next to, and whether it is after.
    fn place(&self, near: [Option<usize>; 2]) -> Option<(At, bool)> {
        let unit = |line: Option<usize>, is_last: bool| match self.map.block(line)? {
            Block::Row(row) => self.file.is_word().then_some(row.table),
            Block::Words(words) if is_last => words.paragraphs.last().copied(),
            Block::Words(words) => words.paragraphs.first().copied(),
        };
        // How far inside something else a place is. What is above every page and the notes are
        // read beside the text and not in it.
        let depth = |at: At| {
            let node = self.file.node(at);
            let is_inside = |node: &Node| matches!(node.tag_name().name(), "tc" | "txbxContent");
            let root = node.document().root_element();
            let is_aside = !matches!(root.tag_name().name(), "document" | "sld");
            node.ancestors().skip(1).filter(is_inside).count() + if is_aside { 100 } else { 0 }
        };
        let [before, after] = near;
        match (unit(before, true), unit(after, false)) {
            (Some(before), Some(after)) => {
                let holds = |at: At| self.file.node(after).ancestors().any(|a| a.id() == at.1);
                let is_in = before.0 == after.0 && holds(before);
                if is_in || depth(after) < depth(before) {
                    Some((after, false))
                } else {
                    Some((before, true))
                }
            }
            (Some(before), None) => {
                let root = self.file.node(before).document().root_element();
                (root.tag_name().name() != "hdr").then_some((before, true))
            }
            (None, Some(after)) => Some((after, false)),
            (None, None) => None,
        }
    }

    /// Adds lines where nothing is said yet: to the end of a letter, or to a slide's first
    /// empty box.
    fn add_to_empty(
        &mut self,
        new: &[Vec<usize>],
        near: [Option<usize>; 2],
    ) -> Option<Result<(), String>> {
        let texts: Vec<_> = new.iter().map(|lines| self.new_line(lines[0])).collect();
        if self.file.is_word() {
            if near[1].is_some_and(|line| self.map.of_line[line].is_none()) {
                return None;
            }
            let part = 0;
            let body = child(self.file.trees.first()?.root_element(), "body")?;
            let body = (part, body.id());
            let w = self.file.prefix(body);
            let mut out = String::new();
            for lines in new {
                if self.table_of(lines[0]).is_some() {
                    out.push_str(&self.new_table(w, part, lines, near));
                    out.push_str(&format!("<{w}p/>"));
                } else {
                    let line = self.new_line(lines[0]);
                    let (look, text) = self.look_of(line, near, body);
                    out.push_str(&look.paragraph(self.file, w, &text));
                }
            }
            self.out.append(body, "sectPr", &out);
            return Some(Ok(()));
        }
        let lines = (0..=near[0]?).rev();
        let number = lines.filter_map(|line| {
            let line = self.old_line(line).strip_prefix("--- Slide ")?;
            line.split(' ').next()?.parse::<usize>().ok()
        });
        let number = number.take(1).next()?;
        let part = self
            .file
            .parts
            .iter()
            .position(|part| part.slide == Some(number))?;
        let is_empty = |body: &Node| {
            let shape = body.parent_element();
            let holder = shape.and_then(|shape| {
                let mut parts = shape.descendants();
                parts.find(|part| part.tag_name().name() == "ph")
            });
            let kind = holder.and_then(|holder| value(holder, "type"));
            let is_own = matches!(kind, Some("sldNum" | "dt" | "ftr" | "hdr"));
            holder.is_some() && !is_own && !body.descendants().any(|text| super::is_text(&text))
        };
        let mut bodies = self.file.trees[part].descendants();
        let body = bodies.find(|node| node.tag_name().name() == "txBody" && is_empty(node))?;
        let first = (part, child(body, "p")?.id());
        self.out.add_text(first, texts[0], true);
        let look = Look::of(self.file, first);
        let p = self.file.prefix(first);
        let rest = texts[1..]
            .iter()
            .map(|text| look.paragraph(self.file, p, text));
        let rest: String = rest.collect();
        self.out.insert(first, true, &rest);
        Some(Ok(()))
    }
}

/// The text of a cell as it is in the file.
fn in_cell(text: &str) -> String {
    text.replace("\\|", "|").replace("<br>", "\n")
}
