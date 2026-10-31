//! Top-level symbols of a source file, one line each, by line-based extraction (ADR 0059).
//!
//! A small scanner tracks brace depth outside strings and comments, so items are recognised
//! only at the top level (and methods one level inside an impl, trait, class or type body),
//! never inside function bodies or string fixtures. Accurate for formatted code; a header
//! split over several lines is shown by its first line.
use std::{path::Path, sync::LazyLock};

use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Go,
    Swift,
}

impl Language {
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        Some(match extension {
            "rs" => Self::Rust,
            "ts" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "py" | "pyi" => Self::Python,
            "go" => Self::Go,
            "swift" => Self::Swift,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SymbolKind {
    Function,
    Method,
    Struct,
    Enum,
    Union,
    Trait,
    Interface,
    Protocol,
    Class,
    Extension,
    Impl,
    Type,
    Module,
    Const,
    Macro,
}

impl SymbolKind {
    /// Holds methods one level inside its body.
    fn is_container(self) -> bool {
        matches!(
            self,
            Self::Impl
                | Self::Trait
                | Self::Class
                | Self::Interface
                | Self::Protocol
                | Self::Extension
                | Self::Struct
                | Self::Enum
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// 1-based.
    pub line: usize,
    /// The header line, trimmed, without a trailing `{` or `{}`, cut to [`MAX_SIGNATURE`]
    /// characters.
    pub signature: String,
    /// The impl, trait, class or type a method belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

pub const MAX_SIGNATURE: usize = 160;

/// The top-level symbols of `source`, in line order.
pub fn extract(language: Language, source: &str) -> Vec<Symbol> {
    match language {
        Language::Python => python(source),
        _ => braced(language, source),
    }
}

#[derive(Clone, Copy)]
struct LineState {
    /// Brace depth at the start of the line.
    depth: usize,
    /// The line starts in code, not inside a string or block comment.
    code: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Scan {
    Code,
    LineComment,
    BlockComment(usize),
    /// Closing quote byte, repeated `count` times (Swift `"""`).
    Str {
        quote: u8,
        count: usize,
        escapes: bool,
    },
    /// A Rust raw string closed by `"` and this many `#`.
    RawStr(usize),
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Brace depth and code-ness at the start of each line.
fn scan(language: Language, source: &str) -> Vec<LineState> {
    let bytes = source.as_bytes();
    let mut states = Vec::with_capacity(bytes.len() / 30 + 1);
    let mut depth = 0usize;
    let mut state = Scan::Code;
    let mut line_start = true;
    let mut i = 0;
    while i <= bytes.len() {
        if line_start {
            states.push(LineState {
                depth,
                code: state == Scan::Code || state == Scan::LineComment,
            });
            line_start = false;
        }
        if i == bytes.len() {
            break;
        }
        let byte = bytes[i];
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        if byte == b'\n' {
            line_start = true;
            match state {
                Scan::LineComment => state = Scan::Code,
                // Only Rust strings, template literals and `"""` span lines; an apostrophe in
                // JSX text or a broken literal must not swallow the rest of the file.
                Scan::Str {
                    quote: b'"' | b'\'',
                    count: 1,
                    ..
                } if language != Language::Rust => state = Scan::Code,
                _ => {}
            }
            i += 1;
            continue;
        }
        match state {
            Scan::LineComment => {}
            Scan::BlockComment(level) => {
                if byte == b'*' && next == b'/' {
                    state = if level > 1 {
                        Scan::BlockComment(level - 1)
                    } else {
                        Scan::Code
                    };
                    i += 1;
                } else if byte == b'/' && next == b'*' && language == Language::Rust {
                    state = Scan::BlockComment(level + 1);
                    i += 1;
                }
            }
            Scan::Str {
                quote,
                count,
                escapes,
            } => {
                if escapes && byte == b'\\' {
                    i += 1;
                } else if byte == quote
                    && bytes[i..].len() >= count
                    && bytes[i..i + count].iter().all(|b| *b == quote)
                {
                    state = Scan::Code;
                    i += count - 1;
                }
            }
            Scan::RawStr(hashes) => {
                if byte == b'"'
                    && bytes.len() > i + hashes
                    && bytes[i + 1..=i + hashes].iter().all(|b| *b == b'#')
                {
                    state = Scan::Code;
                    i += hashes;
                }
            }
            Scan::Code => match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b'/' if next == b'/' => {
                    state = Scan::LineComment;
                    i += 1;
                }
                b'/' if next == b'*' => {
                    state = Scan::BlockComment(1);
                    i += 1;
                }
                b'#' if language == Language::Swift && next == b'"' => {
                    // Swift raw string `#"..."#`: close on `"#`.
                    state = Scan::RawStr(1);
                    i += 1;
                }
                b'r' if language == Language::Rust
                    && (i == 0 || !is_ident(bytes[i - 1]) || {
                        bytes[i - 1] == b'b' && (i < 2 || !is_ident(bytes[i - 2]))
                    }) =>
                {
                    let hashes = bytes[i + 1..].iter().take_while(|b| **b == b'#').count();
                    if bytes.get(i + 1 + hashes) == Some(&b'"') {
                        state = Scan::RawStr(hashes);
                        i += 1 + hashes;
                    }
                }
                b'"' => {
                    let triple = language == Language::Swift
                        && bytes.get(i + 1) == Some(&b'"')
                        && bytes.get(i + 2) == Some(&b'"');
                    state = Scan::Str {
                        quote: b'"',
                        count: if triple { 3 } else { 1 },
                        escapes: true,
                    };
                    if triple {
                        i += 2;
                    }
                }
                b'`' if matches!(
                    language,
                    Language::TypeScript | Language::JavaScript | Language::Go
                ) =>
                {
                    state = Scan::Str {
                        quote: b'`',
                        count: 1,
                        escapes: language != Language::Go,
                    };
                }
                b'\'' => {
                    if language == Language::Rust {
                        // A char literal (`'x'`, `'\n'`, `'é'`), else a lifetime or label.
                        if next == b'\\' {
                            state = Scan::Str {
                                quote: b'\'',
                                count: 1,
                                escapes: true,
                            };
                        } else {
                            let width = source[i + 1..].chars().next().map_or(1, char::len_utf8);
                            if bytes.get(i + 1 + width) == Some(&b'\'') {
                                i += 1 + width;
                            }
                        }
                    } else if language != Language::Swift {
                        state = Scan::Str {
                            quote: b'\'',
                            count: 1,
                            escapes: true,
                        };
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    states
}

/// Matches one item: the symbol kind and its name.
type Matcher = fn(&str) -> Option<(SymbolKind, String)>;

fn braced(language: Language, source: &str) -> Vec<Symbol> {
    let (top, member): (Matcher, Matcher) = match language {
        Language::Rust => (rust_item, rust_method),
        Language::TypeScript | Language::JavaScript => (ts_item, ts_method),
        Language::Go => (go_item, |_| None),
        Language::Swift => (swift_item, swift_method),
        Language::Python => unreachable!("Python is indentation-based"),
    };
    let states = scan(language, source);
    let lines: Vec<&str> = source.split('\n').collect();
    let mut symbols = Vec::new();
    // The container whose body the following depth-1 lines are in.
    let mut container: Option<String> = None;
    let mut opened = false;
    let mut cfg_test = false;
    let mut go_type_block = false;
    for (index, line) in lines.iter().enumerate() {
        let state = states.get(index).copied().unwrap_or(LineState {
            depth: 0,
            code: false,
        });
        if container.is_some() {
            if state.depth >= 1 {
                opened = true;
            } else if opened {
                container = None;
                opened = false;
            }
        }
        if !state.code {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if state.depth == 0 {
            if language == Language::Rust && trimmed.starts_with("#[") {
                cfg_test |= trimmed.starts_with("#[cfg(test)]");
                continue;
            }
            if language == Language::Go {
                if trimmed == "type (" {
                    go_type_block = true;
                    continue;
                }
                if go_type_block {
                    if trimmed.starts_with(')') {
                        go_type_block = false;
                    } else if let Some(caps) = GO_TYPE_SPEC.captures(trimmed) {
                        let name = caps[1].to_owned();
                        symbols.push(symbol(go_type_kind(&caps[2]), name, index, trimmed, None));
                    }
                    continue;
                }
            }
            let skip_test_module = std::mem::take(&mut cfg_test);
            let Some((kind, name)) = top(trimmed) else {
                continue;
            };
            if skip_test_module && kind == SymbolKind::Module {
                continue;
            }
            let end_depth = states.get(index + 1).map_or(0, |next| next.depth);
            let body_on_line_closed = trimmed.contains('{') && end_depth == 0;
            container = (kind.is_container() && !body_on_line_closed).then(|| name.clone());
            opened = false;
            let parent = (kind == SymbolKind::Method).then(|| go_receiver(trimmed));
            symbols.push(symbol(kind, name, index, trimmed, parent.flatten()));
        } else if state.depth == 1 {
            if let Some(parent) = &container {
                if let Some((kind, name)) = member(trimmed) {
                    symbols.push(symbol(kind, name, index, trimmed, Some(parent.clone())));
                }
            }
        }
    }
    symbols
}

fn symbol(
    kind: SymbolKind,
    name: String,
    index: usize,
    line: &str,
    parent: Option<String>,
) -> Symbol {
    Symbol {
        name,
        kind,
        line: index + 1,
        signature: signature(line),
        parent,
    }
}

fn signature(line: &str) -> String {
    let line = line.trim();
    let line = line
        .strip_suffix("{}")
        .unwrap_or(line)
        .trim_end_matches('{')
        .trim_end();
    if line.chars().count() <= MAX_SIGNATURE {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(MAX_SIGNATURE - 1).collect();
    cut.push('…');
    cut
}

macro_rules! regex {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("valid symbol pattern"));
    };
}

const RUST_VIS: &str = r"(?:pub(?:\s*\([^)]*\))?\s+)?";

regex!(
    RUST_FN,
    &format!(
        r#"^{RUST_VIS}(?:default\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+(?:"[^"]*"\s+)?)?fn\s+([A-Za-z_]\w*)"#
    )
);
regex!(
    RUST_TYPE,
    &format!(
        r"^{RUST_VIS}(?:unsafe\s+)?(?:auto\s+)?(struct|enum|union|trait|type|mod)\s+([A-Za-z_]\w*)"
    )
);
regex!(
    RUST_CONST,
    &format!(r"^{RUST_VIS}(?:const|static)\s+(?:mut\s+)?([A-Za-z_]\w*)\s*:")
);
regex!(RUST_MACRO, r"^macro_rules!\s*([A-Za-z_]\w*)");
regex!(RUST_IMPL, r"^(?:unsafe\s+)?impl\b");

fn rust_item(line: &str) -> Option<(SymbolKind, String)> {
    if let Some(caps) = RUST_FN.captures(line) {
        return Some((SymbolKind::Function, caps[1].to_owned()));
    }
    if let Some(caps) = RUST_TYPE.captures(line) {
        let kind = match &caps[1] {
            "struct" => SymbolKind::Struct,
            "enum" => SymbolKind::Enum,
            "union" => SymbolKind::Union,
            "trait" => SymbolKind::Trait,
            "type" => SymbolKind::Type,
            // `mod name;` only points at another file, which the map lists itself.
            _ if line.trim_end().ends_with(';') => return None,
            _ => SymbolKind::Module,
        };
        return Some((kind, caps[2].to_owned()));
    }
    if let Some(caps) = RUST_CONST.captures(line) {
        return Some((SymbolKind::Const, caps[1].to_owned()));
    }
    if let Some(caps) = RUST_MACRO.captures(line) {
        return Some((SymbolKind::Macro, caps[1].to_owned()));
    }
    if RUST_IMPL.is_match(line) {
        return Some((SymbolKind::Impl, rust_impl_name(line)));
    }
    None
}

/// `impl<T> Display for Wrapper<T> where ...` → `Display for Wrapper<T>`.
fn rust_impl_name(line: &str) -> String {
    let rest = line.trim_start_matches("unsafe").trim_start();
    let mut rest = rest["impl".len()..].trim_start();
    if rest.starts_with('<') {
        let mut level = 0;
        for (index, c) in rest.char_indices() {
            match c {
                '<' => level += 1,
                '>' => {
                    level -= 1;
                    if level == 0 {
                        rest = rest[index + 1..].trim_start();
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    let end = [rest.find('{'), rest.find(" where")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(rest.len());
    rest[..end].trim().to_owned()
}

fn rust_method(line: &str) -> Option<(SymbolKind, String)> {
    RUST_FN
        .captures(line)
        .map(|caps| (SymbolKind::Method, caps[1].to_owned()))
}

const TS_EXPORT: &str = r"(?:export\s+)?(?:default\s+)?(?:declare\s+)?";

regex!(
    TS_FUNCTION,
    &format!(r"^{TS_EXPORT}(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)")
);
regex!(
    TS_CLASS,
    &format!(r"^{TS_EXPORT}(?:abstract\s+)?class\s+([A-Za-z_$][\w$]*)")
);
regex!(
    TS_INTERFACE,
    &format!(r"^{TS_EXPORT}interface\s+([A-Za-z_$][\w$]*)")
);
regex!(
    TS_TYPE,
    &format!(r"^{TS_EXPORT}type\s+([A-Za-z_$][\w$]*)\s*(?:<.*>)?\s*=")
);
regex!(
    TS_ENUM,
    &format!(r"^{TS_EXPORT}(?:const\s+)?enum\s+([A-Za-z_$][\w$]*)")
);
regex!(
    TS_BINDING,
    r"^(export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*(?::[^=]*)?=\s*(.*)$"
);
regex!(
    TS_FUNCTION_VALUE,
    r"^(?:async\s+)?(?:function\b|\(.*\)\s*(?::.*)?=>|[A-Za-z_$][\w$]*\s*=>|\(\s*$|<)"
);
regex!(
    TS_MEMBER,
    r"^(?:(?:public|private|protected|static|readonly|abstract|override|async|get|set|declare)\s+)*\*?\s*(#?[A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*(?:\(|(?::[^=]*)?=\s*(?:async\s+)?(?:\(|[A-Za-z_$][\w$]*\s*=>))"
);

fn ts_item(line: &str) -> Option<(SymbolKind, String)> {
    let matchers: [(&LazyLock<Regex>, SymbolKind); 5] = [
        (&TS_FUNCTION, SymbolKind::Function),
        (&TS_CLASS, SymbolKind::Class),
        (&TS_INTERFACE, SymbolKind::Interface),
        (&TS_TYPE, SymbolKind::Type),
        (&TS_ENUM, SymbolKind::Enum),
    ];
    for (regex, kind) in matchers {
        if let Some(caps) = regex.captures(line) {
            return Some((kind, caps[1].to_owned()));
        }
    }
    let caps = TS_BINDING.captures(line)?;
    if TS_FUNCTION_VALUE.is_match(caps[3].trim()) {
        Some((SymbolKind::Function, caps[2].to_owned()))
    } else if caps.get(1).is_some() {
        Some((SymbolKind::Const, caps[2].to_owned()))
    } else {
        None
    }
}

const TS_NOT_METHODS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "new", "super", "this", "await",
    "typeof", "delete", "throw", "else", "do", "try", "yield",
];

fn ts_method(line: &str) -> Option<(SymbolKind, String)> {
    let caps = TS_MEMBER.captures(line)?;
    let name = &caps[1];
    (!TS_NOT_METHODS.contains(&name)).then(|| (SymbolKind::Method, name.to_owned()))
}

regex!(
    GO_METHOD,
    r"^func\s*\(\s*(?:[A-Za-z_]\w*\s+)?\*?\s*([A-Za-z_]\w*)(?:\[[^\]]*\])?\s*\)\s*([A-Za-z_]\w*)"
);
regex!(GO_FUNC, r"^func\s+([A-Za-z_]\w*)");
regex!(GO_TYPE, r"^type\s+([A-Za-z_]\w*)(?:\[[^\]]*\])?\s+(\S+)");
regex!(GO_TYPE_SPEC, r"^([A-Za-z_]\w*)(?:\[[^\]]*\])?\s+(\S+)");
regex!(GO_VALUE, r"^(?:const|var)\s+([A-Z]\w*)");

fn go_type_kind(definition: &str) -> SymbolKind {
    match definition {
        "struct" | "struct{" | "struct{}" => SymbolKind::Struct,
        "interface" | "interface{" | "interface{}" => SymbolKind::Interface,
        _ => SymbolKind::Type,
    }
}

fn go_item(line: &str) -> Option<(SymbolKind, String)> {
    if let Some(caps) = GO_METHOD.captures(line) {
        return Some((SymbolKind::Method, caps[2].to_owned()));
    }
    if let Some(caps) = GO_FUNC.captures(line) {
        return Some((SymbolKind::Function, caps[1].to_owned()));
    }
    if let Some(caps) = GO_TYPE.captures(line) {
        return Some((go_type_kind(&caps[2]), caps[1].to_owned()));
    }
    GO_VALUE
        .captures(line)
        .map(|caps| (SymbolKind::Const, caps[1].to_owned()))
}

/// The receiver type of a Go method line; `None` for any other line.
fn go_receiver(line: &str) -> Option<String> {
    GO_METHOD.captures(line).map(|caps| caps[1].to_owned())
}

const SWIFT_MODIFIERS: &str = r"(?:(?:@\w+(?:\([^)]*\))?|public|private|fileprivate|internal|open|final|static|class|override|mutating|nonmutating|indirect|nonisolated|convenience|required|dynamic|lazy|weak|unowned|package)(?:\([^)]*\))?\s+)*";

regex!(
    SWIFT_FUNC,
    &format!(r"^{SWIFT_MODIFIERS}func\s+([A-Za-z_]\w*|[^\s(<]+)")
);
regex!(
    SWIFT_TYPE,
    &format!(r"^{SWIFT_MODIFIERS}(class|struct|enum|protocol|extension|actor)\s+([A-Za-z_][\w.]*)")
);
regex!(
    SWIFT_ALIAS,
    &format!(r"^{SWIFT_MODIFIERS}typealias\s+([A-Za-z_]\w*)")
);
regex!(
    SWIFT_INIT,
    &format!(r"^{SWIFT_MODIFIERS}(init|deinit)\b[?!]?")
);

fn swift_item(line: &str) -> Option<(SymbolKind, String)> {
    if let Some(caps) = SWIFT_FUNC.captures(line) {
        return Some((SymbolKind::Function, caps[1].to_owned()));
    }
    if let Some(caps) = SWIFT_TYPE.captures(line) {
        let kind = match &caps[1] {
            "struct" => SymbolKind::Struct,
            "enum" => SymbolKind::Enum,
            "protocol" => SymbolKind::Protocol,
            "extension" => SymbolKind::Extension,
            _ => SymbolKind::Class,
        };
        return Some((kind, caps[2].to_owned()));
    }
    SWIFT_ALIAS
        .captures(line)
        .map(|caps| (SymbolKind::Type, caps[1].to_owned()))
}

fn swift_method(line: &str) -> Option<(SymbolKind, String)> {
    if let Some(caps) = SWIFT_FUNC.captures(line) {
        return Some((SymbolKind::Method, caps[1].to_owned()));
    }
    SWIFT_INIT
        .captures(line)
        .map(|caps| (SymbolKind::Method, caps[1].to_owned()))
}

regex!(PY_DEF, r"^(\s*)(?:async\s+)?def\s+([A-Za-z_]\w*)");
regex!(PY_CLASS, r"^class\s+([A-Za-z_]\w*)");
regex!(PY_CONST, r"^([A-Z][A-Z0-9_]*)\s*(?::[^=]+)?=[^=]");

fn python(source: &str) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    let mut class: Option<String> = None;
    let mut body_indent: Option<usize> = None;
    let mut in_string: Option<&str> = None;
    for (index, line) in source.split('\n').enumerate() {
        let starts_in_string = in_string.is_some();
        for quote in ["\"\"\"", "'''"] {
            let count = line.matches(quote).count();
            if count % 2 == 1 {
                in_string = match in_string {
                    Some(open) if open == quote => None,
                    None => Some(quote),
                    other => other,
                };
            }
        }
        if starts_in_string {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            if !trimmed.starts_with(['@', ')', ']', '}']) {
                class = None;
                body_indent = None;
            }
            if let Some(caps) = PY_CLASS.captures(line) {
                class = Some(caps[1].to_owned());
                symbols.push(symbol(
                    SymbolKind::Class,
                    caps[1].to_owned(),
                    index,
                    trimmed.trim_end_matches(':'),
                    None,
                ));
            } else if let Some(caps) = PY_DEF.captures(line) {
                symbols.push(symbol(
                    SymbolKind::Function,
                    caps[2].to_owned(),
                    index,
                    trimmed.trim_end_matches(':'),
                    None,
                ));
            } else if let Some(caps) = PY_CONST.captures(line) {
                symbols.push(symbol(
                    SymbolKind::Const,
                    caps[1].to_owned(),
                    index,
                    trimmed,
                    None,
                ));
            }
            continue;
        }
        let Some(parent) = &class else {
            continue;
        };
        let body = *body_indent.get_or_insert(indent);
        if indent != body {
            continue;
        }
        if let Some(caps) = PY_DEF.captures(line) {
            symbols.push(symbol(
                SymbolKind::Method,
                caps[2].to_owned(),
                index,
                trimmed.trim_end_matches(':'),
                Some(parent.clone()),
            ));
        }
    }
    symbols
}

#[cfg(test)]
#[path = "repo_symbols_tests.rs"]
mod tests;
