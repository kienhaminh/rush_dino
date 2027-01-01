//! A long text in parts of whole lines, so a bot reads a file of any length in bounded reads.

/// Lines `from` to `to` (from 1) of `total`, exactly as they are in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::client) struct Part {
    pub text: String,
    pub from: usize,
    pub to: usize,
    pub total: usize,
}

/// The lines after the first `offset`, at most `limit` of them and `max_bytes` in all. A line that
/// alone passes `max_bytes` is cut, and says so.
pub(in crate::client) fn part(
    text: &str,
    offset: usize,
    limit: Option<usize>,
    max_bytes: usize,
) -> Result<Part, String> {
    let total = text.lines().count();
    if offset >= total && offset > 0 {
        return Err(format!(
            "The file has {total} lines, so offset {offset} is past its end"
        ));
    }
    let mut out = String::new();
    let mut to = offset;
    for line in text
        .split_inclusive('\n')
        .skip(offset)
        .take(limit.unwrap_or(usize::MAX))
    {
        if out.len() + line.len() > max_bytes {
            if out.is_empty() {
                let note = format!(
                    "\n[line {} is {} bytes long and is cut here]\n",
                    offset + 1,
                    line.len()
                );
                let end = line.floor_char_boundary(max_bytes - note.len());
                out = format!("{}{note}", &line[..end]);
                to += 1;
            }
            break;
        }
        out.push_str(line);
        to += 1;
    }
    Ok(Part {
        text: out,
        from: (offset + 1).min(total),
        to,
        total,
    })
}

/// The text with every line longer than `most` bytes going on in the next, at a space if there is
/// one near.
pub(in crate::client) fn wrapped(text: &str, most: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        while rest.trim_end_matches('\n').len() > most {
            let end = rest.floor_char_boundary(most);
            let space = rest[..end].rfind([' ', '\t']).filter(|at| at * 2 > most);
            let (now, then) = rest.split_at(space.map_or(end, |at| at + 1));
            out.push_str(now);
            out.push('\n');
            rest = then;
        }
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_part_splits_utf8_lines_losslessly_within_byte_limit() {
        let text: String = (1..=500)
            .map(|n| format!("line {n} — đủ dấu\r\n"))
            .collect();
        let mut joined = String::new();
        let mut offset = 0;
        while offset < 500 {
            let next = part(&text, offset, None, 1000).unwrap();
            assert!(next.text.len() <= 1000 && next.to > offset);
            assert_eq!((next.from, next.total), (offset + 1, 500));
            joined.push_str(&next.text);
            offset = next.to;
        }
        assert_eq!(joined, text);
        let some = part("a\nb\nc", 1, Some(1), 1000).unwrap();
        assert_eq!((some.text.as_str(), some.from, some.to), ("b\n", 2, 2));
    }

    #[test]
    fn wrapped_breaks_long_utf8_lines_at_spaces_without_losing_content() {
        let text = format!("short\n{}\n{}\nend", "chữ và ".repeat(300), "đ".repeat(500));
        let wrapped = wrapped(&text, 100);
        assert!(wrapped.lines().all(|line| line.len() <= 100));
        assert_eq!(wrapped.replace('\n', ""), text.replace('\n', ""));
        assert!(wrapped.lines().nth(1).unwrap().ends_with("và "));
    }

    #[test]
    fn text_part_handles_empty_input_out_of_range_offset_and_oversized_line() {
        let empty = part("", 0, None, 1000).unwrap();
        assert_eq!((empty.from, empty.to, empty.total), (0, 0, 0));
        assert!(part("a\nb\n", 2, None, 1000).is_err());
        let line = format!("{}\nnext\n", "đ".repeat(4000));
        let cut = part(&line, 0, None, 1000).unwrap();
        assert!(cut.text.len() <= 1000);
        assert!(
            cut.text
                .ends_with("[line 1 is 8001 bytes long and is cut here]\n")
        );
        assert_eq!((cut.to, cut.total), (1, 2));
        assert_eq!(part(&line, 1, None, 1000).unwrap().text, "next\n");
    }
}
