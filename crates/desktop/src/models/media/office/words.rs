//! The words of a page the converters wrote, a line for each paragraph and each row of a table.

/// The text of the page, with a tab between the cells of a row and a line before each slide.
pub(super) fn of(page: &str) -> String {
    let slides = page.matches(SLIDE).count();
    let mut words = Words::default();
    let mut slide = 0;
    let mut rest = page;
    while let Some(at) = rest.find('<') {
        words.add(&rest[..at]);
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let Some((tag, after)) = rest[1..].split_once('>') else {
            return words.done();
        };
        if rest.starts_with(SLIDE) {
            slide += 1;
            words.line();
            words
                .out
                .push_str(&format!("\n--- Slide {slide} of {slides} ---\n"));
        }
        rest = after;
        let (closes, tag) = tag
            .strip_prefix('/')
            .map_or((false, tag), |tag| (true, tag));
        let end = tag.find(|letter: char| !letter.is_ascii_alphanumeric());
        let name = tag[..end.unwrap_or(tag.len())].to_ascii_lowercase();
        match name.as_str() {
            "style" | "script" | "title" if !closes => {
                let end = rest.to_ascii_lowercase().find(&format!("</{name}"));
                rest = end.map_or("", |end| &rest[end..]);
            }
            "td" | "th" if closes => words.cell_ends(),
            "td" | "th" => words.cell_begins(),
            "p" | "div" | "br" | "li" | "tr" | "table" | "h1" | "h2" | "h3" | "h4" | "h5"
            | "h6" => words.line(),
            _ => {}
        }
    }
    words.add(rest);
    words.done()
}

const SLIDE: &str = "<div class=\"slide\"";

#[derive(Default)]
struct Words {
    out: String,
    /// How many cells are open, one in the other.
    cells: usize,
    /// Where the row's cells began, once it has one.
    row: Option<usize>,
    /// Blanks stand before what comes next.
    apart: bool,
}

impl Words {
    fn add(&mut self, text: &str) {
        for (at, word) in text.split([' ', '\n', '\r', '\t']).enumerate() {
            self.apart |= at > 0;
            if word.is_empty() {
                continue;
            }
            if self.apart && !self.out.is_empty() && !self.out.ends_with(['\n', '\t', ' ']) {
                self.out.push(' ');
            }
            self.apart = false;
            self.out.push_str(&read(word));
        }
    }

    /// Ends the line, or only the word inside a cell, which stays on the line of its row.
    fn line(&mut self) {
        if self.cells > 0 {
            self.apart = true;
            return;
        }
        self.row = None;
        self.apart = false;
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    fn cell_begins(&mut self) {
        self.cells += 1;
        if self.cells > 1 {
            self.apart = true;
            return;
        }
        if self.row.is_some() {
            self.out.push('\t');
        }
        self.row = self.row.or(Some(self.out.len()));
        self.apart = false;
    }

    fn cell_ends(&mut self) {
        self.cells = self.cells.saturating_sub(1);
        self.apart = self.cells > 0;
    }

    fn done(self) -> String {
        let mut done = String::with_capacity(self.out.len());
        for line in self.out.lines().map(str::trim_end) {
            if !(line.is_empty() && (done.is_empty() || done.ends_with("\n\n"))) {
                done.push_str(line);
                done.push('\n');
            }
        }
        done.truncate(done.trim_end().len());
        done
    }
}

/// A word with its letters that are written as names or numbers.
fn read(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let known = after.split_once(';').and_then(|(name, after)| {
            let number = name.strip_prefix('#');
            let letter = match (number.and_then(|n| n.strip_prefix(['x', 'X'])), number) {
                (Some(code), _) => char::from_u32(u32::from_str_radix(code, 16).ok()?)?,
                (None, Some(code)) => char::from_u32(code.parse().ok()?)?,
                _ => match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => ' ',
                    _ => return None,
                },
            };
            Some((letter, after))
        });
        (out, rest) = match known {
            Some((letter, after)) => {
                out.push(if letter == '\u{a0}' { ' ' } else { letter });
                (out, after)
            }
            None => {
                out.push('&');
                (out, after)
            }
        };
    }
    out.push_str(&rest.replace('\u{a0}', " "));
    out
}

#[cfg(test)]
mod tests {
    use super::of;

    // Failure cases: the cells of a row run together or stand under each other, a style sheet
    // is read as text, and letters stay in the names HTML gives them.
    #[test]
    fn a_page_is_read_as_lines_and_rows() {
        let letter = "<html><head><title>t</title><style>td{white-space:pre}</style></head><body><!-- a > b -->\n\
            <p class=\"p1\">H\u{1ee3}p <b>đ</b>ồng&nbsp;s&#7889; 1 &amp; 2 &lt;A&gt; R&D</p>\n<p><br></p>\
            <table><tr><td><div><p>Kho\u{1ea3}n</p><p>m\u{1ee5}c</p></div></td><td></td><td>Gi\u{e1}</td></tr>\n\
            <tr><td>A</td><td>2</td><td>5 000</td></tr></table><p>H\u{1ebf}t</p></body></html>";
        assert_eq!(
            of(letter),
            "Hợp đồng số 1 & 2 <A> R&D\nKhoản mục\t\tGiá\nA\t2\t5 000\nHết"
        );
        let slide = "<div class=\"slide\" style=\"top:0\"><div class=\"s0\"></div><p><span>K\u{1ebf} </span><span>ho</span><span>ạch</span></p></div>";
        assert_eq!(
            of(&slide.repeat(2)),
            "--- Slide 1 of 2 ---\nKế hoạch\n\n--- Slide 2 of 2 ---\nKế hoạch"
        );
        assert_eq!(of("a <b"), "a");
        assert_eq!(of("&#x110; &bogus; &"), "Đ &bogus; &");
    }
}
