//! Telegram sends plain text, so translate Markdown tables into readable records.

fn cells(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let mut cells = vec![String::new()];
    let mut chars = line.chars().peekable();
    let mut code_ticks = 0;
    let mut has_pipe = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cells.last_mut().unwrap().push('|');
            }
            '\\' if chars.peek() == Some(&'\\') => {
                chars.next();
                cells.last_mut().unwrap().push_str("\\\\");
            }
            '`' => {
                let mut count = 1;
                while chars.peek() == Some(&'`') {
                    chars.next();
                    count += 1;
                }
                if code_ticks == 0 {
                    code_ticks = count;
                } else if code_ticks == count {
                    code_ticks = 0;
                }
                cells.last_mut().unwrap().push_str(&"`".repeat(count));
            }
            '|' if code_ticks == 0 => {
                has_pipe = true;
                cells.push(String::new());
            }
            _ => cells.last_mut().unwrap().push(ch),
        }
    }
    if !has_pipe {
        return None;
    }
    if line.starts_with('|') {
        cells.remove(0);
    }
    if line.ends_with('|') && cells.last().is_some_and(|cell| cell.is_empty()) {
        cells.pop();
    }
    Some(
        cells
            .into_iter()
            .map(|cell| cell.trim().to_owned())
            .collect(),
    )
}

fn separator(cell: &str) -> bool {
    let cell = cell.trim().trim_matches(':');
    !cell.is_empty() && cell.bytes().all(|byte| byte == b'-')
}

fn row_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 || trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        return None;
    }
    cells(line)
}

pub(super) fn render_tables(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut fence: Option<(char, usize)> = None;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        if indent <= 3 {
            if let Some(ch @ ('`' | '~')) = trimmed.chars().next() {
                let count = trimmed.chars().take_while(|c| *c == ch).count();
                if count >= 3 {
                    match fence {
                        None => fence = Some((ch, count)),
                        Some((open, n)) if open == ch && count >= n => fence = None,
                        _ => {}
                    }
                    out.push_str(line);
                    index += 1;
                    continue;
                }
            }
        }
        if fence.is_none() && indent <= 3 && index + 2 < lines.len() {
            if let (Some(headers), Some(divider), Some(_)) = (
                cells(line),
                cells(lines[index + 1]),
                row_cells(lines[index + 2]),
            ) {
                if !headers.is_empty()
                    && headers.len() == divider.len()
                    && divider.iter().all(|cell| separator(cell))
                {
                    // Keep expansion linear even when a very long heading has many rows.
                    // Print long headings once and refer to them by column number.
                    let labels: Vec<Option<&str>> = headers
                        .iter()
                        .map(|header| {
                            if header.chars().count() > 80 {
                                None
                            } else {
                                Some(header.as_str())
                            }
                        })
                        .collect();
                    for (column, header) in headers.iter().enumerate() {
                        if labels[column].is_none() {
                            out.push_str(&format!("Column {}: {}\n", column + 1, header));
                        }
                    }
                    index += 2;
                    let mut first = true;
                    while index < lines.len() {
                        let Some(row) = row_cells(lines[index]) else {
                            break;
                        };
                        if !first {
                            out.push('\n');
                        }
                        first = false;
                        for (column, value) in row.iter().enumerate() {
                            let fallback = format!("Column {}", column + 1);
                            let label = labels
                                .get(column)
                                .copied()
                                .flatten()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&fallback);
                            out.push_str(label);
                            out.push_str(": ");
                            out.push_str(value);
                            out.push('\n');
                        }
                        index += 1;
                    }
                    if index == lines.len() && !text.ends_with('\n') {
                        out.pop();
                    }
                    continue;
                }
            }
        }
        out.push_str(line);
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::render_tables;
    use crate::telegram::client::chunk_telegram_text;

    #[test]
    fn converts_table_rows_and_preserves_surrounding_text() {
        let text = "Summary\n\n| Name | Value |\n| :--- | ---: |\n| A | 1 |\n| B | 2 |\n\nDone.";
        assert_eq!(
            render_tables(text),
            "Summary\n\nName: A\nValue: 1\n\nName: B\nValue: 2\n\nDone."
        );
    }

    #[test]
    fn preserves_fences_and_handles_escaped_pipes_and_extra_cells() {
        let text = "```md\n| A | B |\n|---|---|\n| x | y |\n```\n\nA | B\n--- | ---\nx\\|y | `p|q` | extra";
        assert_eq!(
            render_tables(text),
            "```md\n| A | B |\n|---|---|\n| x | y |\n```\n\nA: x|y\nB: `p|q`\nColumn 3: extra"
        );
    }

    #[test]
    fn ignores_non_tables_and_chunks_expanded_output() {
        let ordinary = "a | b\nnot | a separator\nx | y\n";
        assert_eq!(render_tables(ordinary), ordinary);
        let text = format!(
            "| Long header | Value |\n|---|---|\n{}",
            "| item | result |\n".repeat(400)
        );
        let rendered = render_tables(&text);
        let chunks = chunk_telegram_text(&rendered, 4000);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|chunk| chunk.chars().count() <= 4000));
        assert_eq!(rendered.matches("Long header: item").count(), 400);
    }

    #[test]
    fn long_headers_are_printed_only_once() {
        let heading = "h".repeat(5000);
        let text = format!(
            "| {heading} | B |\n|---|---|\n{}",
            "| x | y |\n".repeat(500)
        );
        let rendered = render_tables(&text);
        assert_eq!(rendered.matches(&heading).count(), 1);
        assert_eq!(rendered.matches("Column 1: x").count(), 500);
        assert!(rendered.len() < text.len() * 5);
    }
}
