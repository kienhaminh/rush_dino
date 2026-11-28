/// Wrappers that run the next command, with the flags that take a value.
const WRAPPERS: [(&str, &[&str]); 9] = [
    ("env", &["-u", "-C", "-S"]),
    ("command", &[]),
    ("builtin", &[]),
    ("exec", &[]),
    ("nohup", &[]),
    ("time", &[]),
    ("nice", &["-n"]),
    ("timeout", &["-s", "-k"]),
    ("xargs", &["-n", "-I", "-P", "-L", "-s", "-d", "-E", "-a"]),
];

/// Whether `command` contains an unquoted/double-quoted shell substitution (`$(`, backtick,
/// `<(`, `>(`) or unclosed quotes (treated conservatively as potentially containing one).
///
/// Literal text is not a substitution: single-quoted text, comments, `$((...))` holding only
/// arithmetic (names, numbers, `$name`, operators; a name's value can still be evaluated, as in
/// `(( a ))`, which is not flagged either), and the body of one plain quoted heredoc per line
/// (`<<'EOF'` or `<<"EOF"` with a name for the delimiter, after a space, with no unquoted bracket earlier).
/// Anything the scan cannot read safely counts as a substitution: every other heredoc form,
/// ANSI-C quotes `$'...'`, and carriage returns.
///
/// Backslash-newline line continuations outside single quotes, comments, and heredoc bodies are
/// collapsed before scanning so multi-line commands run normally without hiding split tokens like
/// `$\n(...)` or `<<E\nX`.
pub fn has_shell_substitution(command: &str) -> bool {
    let Some(chars) = strip_line_continuations(command) else {
        return true;
    };
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut quote = Quote::None;
    // An unquoted `(`, `[` or `{` anywhere earlier: after one, `<<` is not read as a heredoc and `#`
    // is not read as a comment, since either could sit inside an expansion or a subscript, which
    // may run across lines.
    let mut bracketed = false;
    // Whether this character starts a word: after an unescaped space, tab, newline or `;&|()`.
    let mut word_start = true;
    // The quoted heredoc opened on this line, whose body starts on the next one.
    let mut pending: Option<String> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\r' {
            return true;
        }
        let starts_word = word_start;
        word_start = false;
        match quote {
            Quote::Single => {
                if c == '\'' {
                    quote = Quote::None;
                }
            }
            Quote::Double => match c {
                '\\' => i += 1,
                '"' => quote = Quote::None,
                '`' => return true,
                '$' if next == Some('(') => match arithmetic_end(&chars, i) {
                    Some(end) => {
                        i = end;
                        continue;
                    }
                    None => return true,
                },
                _ => {}
            },
            Quote::None => match c {
                '\\' => i += 1,
                '$' if next == Some('\'') => return true,
                '\'' => quote = Quote::Single,
                '"' => quote = Quote::Double,
                '`' => return true,
                '#' if starts_word && !bracketed => {
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                    continue;
                }
                '$' if next == Some('(') => match arithmetic_end(&chars, i) {
                    Some(end) => {
                        i = end;
                        continue;
                    }
                    None => return true,
                },
                '<' | '>' if next == Some('(') => return true,
                '<' if next == Some('<') && chars.get(i + 2) == Some(&'<') => {
                    i += 3;
                    continue;
                }
                '<' if next == Some('<') => {
                    let after_space = i > 0 && matches!(chars[i - 1], ' ' | '\t');
                    let Some((delimiter, end)) = quoted_heredoc(&chars, i + 2) else {
                        return true;
                    };
                    if !after_space || bracketed || pending.is_some() {
                        return true;
                    }
                    pending = Some(delimiter);
                    i = end;
                    continue;
                }
                '(' | '[' | '{' => {
                    // A bracketed word can run across lines, so a heredoc body may not start at
                    // the next newline.
                    if pending.is_some() {
                        return true;
                    }
                    bracketed = true;
                    word_start = c == '(';
                }
                ' ' | '\t' | ';' | '&' | '|' | ')' => word_start = true,
                '\n' => {
                    word_start = true;
                    if let Some(delimiter) = pending.take() {
                        // Skip the literal body up to and including the delimiter line.
                        i += 1;
                        loop {
                            if i >= chars.len() {
                                return true;
                            }
                            let line_end = chars[i..]
                                .iter()
                                .position(|&c| c == '\n')
                                .map_or(chars.len(), |offset| i + offset);
                            let is_end = chars[i..line_end].iter().copied().eq(delimiter.chars());
                            i = line_end + 1;
                            if is_end {
                                break;
                            }
                        }
                        continue;
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    quote != Quote::None || pending.is_some()
}

/// Removes POSIX backslash-newline line continuations outside single quotes, `#` comments, and
/// plain quoted heredoc bodies, returning `None` when the input uses `\r` or brackets before a
/// heredoc that cannot be safely delimited.
fn strip_line_continuations(command: &str) -> Option<Vec<char>> {
    if command.contains('\r') {
        return None;
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let chars: Vec<char> = command.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut quote = Quote::None;
    let mut bracketed = false;
    let mut word_start = true;
    let mut pending: Option<String> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let starts_word = word_start;
        word_start = false;
        match quote {
            Quote::Single => {
                out.push(c);
                if c == '\'' {
                    quote = Quote::None;
                }
            }
            Quote::Double => {
                if c == '\\' {
                    if next == Some('\n') {
                        i += 2;
                        continue;
                    }
                    out.push(c);
                    if let Some(n) = next {
                        out.push(n);
                    }
                    i += 2;
                    continue;
                }
                out.push(c);
                if c == '"' {
                    quote = Quote::None;
                }
            }
            Quote::None => match c {
                '\\' => {
                    if next == Some('\n') {
                        word_start = starts_word;
                        i += 2;
                        continue;
                    }
                    out.push(c);
                    if let Some(n) = next {
                        out.push(n);
                    }
                    i += 2;
                    continue;
                }
                '\'' => {
                    quote = Quote::Single;
                    out.push(c);
                }
                '"' => {
                    quote = Quote::Double;
                    out.push(c);
                }
                '#' if starts_word && !bracketed => {
                    while i < chars.len() && chars[i] != '\n' {
                        out.push(chars[i]);
                        i += 1;
                    }
                    continue;
                }
                '<' if next == Some('<') && chars.get(i + 2) != Some(&'<') => {
                    let after_space = matches!(out.last(), Some(' ' | '\t'));
                    if let Some((delimiter, end)) = quoted_heredoc(&chars, i + 2) {
                        if after_space && !bracketed && pending.is_none() {
                            pending = Some(delimiter);
                            out.extend_from_slice(&chars[i..end]);
                            i = end;
                            continue;
                        }
                    }
                    out.push(c);
                }
                '(' | '[' | '{' => {
                    if pending.is_some() {
                        return None;
                    }
                    bracketed = true;
                    word_start = c == '(';
                    out.push(c);
                }
                ' ' | '\t' | ';' | '&' | '|' | ')' => {
                    word_start = true;
                    out.push(c);
                }
                '\n' => {
                    word_start = true;
                    out.push('\n');
                    if let Some(delimiter) = pending.take() {
                        i += 1;
                        loop {
                            if i >= chars.len() {
                                return Some(out);
                            }
                            let line_end = chars[i..]
                                .iter()
                                .position(|&ch| ch == '\n')
                                .map_or(chars.len(), |offset| i + offset);
                            let is_end = chars[i..line_end].iter().copied().eq(delimiter.chars());
                            out.extend_from_slice(&chars[i..line_end]);
                            if line_end < chars.len() {
                                out.push('\n');
                            }
                            i = line_end + 1;
                            if is_end {
                                break;
                            }
                        }
                        continue;
                    }
                }
                _ => out.push(c),
            },
        }
        i += 1;
    }
    Some(out)
}

/// The delimiter and the index past it when `<<` is followed by `'NAME'` or `"NAME"` (a shell
/// name) and then a space, tab, newline or the end; `None` for any other heredoc form.
fn quoted_heredoc(chars: &[char], start: usize) -> Option<(String, usize)> {
    let quote = *chars.get(start)?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let close = start + 1 + chars[start + 1..].iter().position(|&c| c == quote)?;
    let word: String = chars[start + 1..close].iter().collect();
    let mut name = word.chars();
    let valid = name
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.all(|c| c.is_ascii_alphanumeric() || c == '_');
    let after = chars.get(close + 1).copied();
    (valid && matches!(after, None | Some(' ' | '\t' | '\n'))).then_some((word, close + 1))
}

/// The index just past `$((...))` starting at `start` (the `$`) when the parentheses hold only
/// arithmetic: names, numbers, `$name`, spaces and operators. `None` for anything else, including
/// nested parentheses, quotes or another `$(`, which the caller treats as a substitution.
fn arithmetic_end(chars: &[char], start: usize) -> Option<usize> {
    if chars.get(start + 2) != Some(&'(') {
        return None;
    }
    let mut i = start + 3;
    while i < chars.len() {
        match chars[i] {
            ')' => return (chars.get(i + 1) == Some(&')')).then_some(i + 2),
            '$' => {
                if !chars.get(i + 1).is_some_and(|n| {
                    n.is_ascii_alphanumeric() || *n == '_' || *n == '?' || *n == '#'
                }) {
                    return None;
                }
            }
            c if c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '_' | ' '
                        | '+'
                        | '-'
                        | '*'
                        | '/'
                        | '%'
                        | '<'
                        | '>'
                        | '='
                        | '!'
                        | '&'
                        | '|'
                        | '^'
                        | '~'
                        | '?'
                        | ':'
                        | ','
                ) => {}
            _ => return None,
        }
        i += 1;
    }
    None
}

pub(super) struct Segment {
    pub(super) words: Vec<String>,
    pub(super) piped: bool,
}

#[derive(Default)]
struct Lexer {
    segments: Vec<Segment>,
    words: Vec<String>,
    word: String,
    in_word: bool,
    pipe_next: bool,
}

impl Lexer {
    fn push(&mut self, c: char) {
        self.in_word = true;
        self.word.push(c);
    }

    fn end_word(&mut self) {
        if self.in_word {
            self.words.push(std::mem::take(&mut self.word));
            self.in_word = false;
        }
    }

    fn end_segment(&mut self) {
        self.end_word();
        if !self.words.is_empty() {
            self.segments.push(Segment {
                words: std::mem::take(&mut self.words),
                piped: std::mem::take(&mut self.pipe_next),
            });
        }
    }
}

/// Splits on unquoted `; & | ( ) `` ` and newlines; quotes group a word and are dropped.
pub(super) fn parse(command: &str) -> Vec<Segment> {
    let mut lexer = Lexer::default();
    let mut chars = command.chars().peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                lexer.in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    lexer.word.push(q);
                }
            }
            '"' => {
                lexer.in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => lexer.word.extend(chars.next()),
                        _ => lexer.word.push(q),
                    }
                }
            }
            '\\' => {
                lexer.in_word = true;
                lexer.word.extend(chars.next());
            }
            ' ' | '\t' => lexer.end_word(),
            '&' if matches!(previous, '>' | '<') => lexer.push(c),
            ';' | '\n' | '&' | '(' | ')' | '`' => lexer.end_segment(),
            '|' => {
                lexer.end_segment();
                if chars.peek() == Some(&'|') {
                    chars.next();
                } else {
                    lexer.pipe_next = true;
                }
            }
            _ => lexer.push(c),
        }
        previous = c;
    }
    lexer.end_segment();
    lexer.segments
}

#[derive(Clone, Copy)]
pub(super) struct Command<'a> {
    pub(super) name: &'a str,
    pub(super) args: &'a [String],
}

impl<'a> Command<'a> {
    /// The program of a segment, past leading `VAR=value` words and wrappers such as `env` or `xargs`.
    pub(super) fn of(words: &'a [String]) -> Option<Self> {
        let mut at = 0;
        loop {
            let word = words.get(at)?;
            if word.contains('=') && !word.starts_with('-') {
                at += 1;
                continue;
            }
            let name = word.rsplit('/').next().unwrap_or(word);
            let Some((_, valued)) = WRAPPERS.iter().find(|(wrapper, _)| *wrapper == name) else {
                return Some(Self {
                    name,
                    args: &words[at + 1..],
                });
            };
            at += 1;
            while let Some(flag) = words.get(at) {
                let takes_value = valued.contains(&flag.as_str());
                let option = flag.starts_with('-') || (name == "env" && flag.contains('='));
                if !(option || name == "timeout" && flag.parse::<f64>().is_ok()) {
                    break;
                }
                at += 1 + usize::from(takes_value);
            }
        }
    }

    pub(super) fn flag(&self, short: char, long: &str) -> bool {
        self.args.iter().any(|arg| {
            arg == long
                || (arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains(short))
        })
    }
}
