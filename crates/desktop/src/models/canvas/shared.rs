//! What the frames of a canvas share: stylesheets and scripts of My Space that they link. A
//! sheet's custom properties are the design's named colors, fonts and sizes, and its one-class
//! rules are text styles and controls such as `.button`. An edit writes one value; every other
//! byte stays as it was written.
use std::ops::Range;

use super::Doc;
use super::markup::{is_one_value, is_property};

/// What a stylesheet holds that frames use by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sheet {
    pub tokens: Vec<Token>,
    pub classes: Vec<Class>,
    /// The sheets it brings in, as it writes them.
    pub imports: Vec<String>,
}

/// A named value: a custom property of `:root`, called without its dashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub name: String,
    pub value: String,
}

/// A rule for one class, called without its dot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    pub style: Vec<(String, String)>,
}

// ---- Reading ---------------------------------------------------------------------------------

/// One statement of a stylesheet or a rule, in bytes.
enum Piece {
    Rule {
        prelude: Range<usize>,
        body: Range<usize>,
    },
    /// `name: value` or an at-rule without a block, up to its `;`.
    Line(Range<usize>),
}

/// The end of the comment, string or escape that starts at `at`.
fn past(css: &str, at: usize) -> Option<usize> {
    let rest = &css[at..];
    let first = rest.chars().next()?;
    if let Some(comment) = rest.strip_prefix("/*") {
        return Some(comment.find("*/").map_or(css.len(), |end| at + end + 4));
    }
    if first == '\\' {
        return Some(at + 1 + rest[1..].chars().next().map_or(0, char::len_utf8));
    }
    if !matches!(first, '"' | '\'') {
        return None;
    }
    let mut skip = false;
    for (i, c) in rest.char_indices().skip(1) {
        if std::mem::take(&mut skip) {
            continue;
        }
        match c {
            '\\' => skip = true,
            // A string never goes past its line.
            '\n' => return Some(at + i),
            c if c == first => return Some(at + i + 1),
            _ => {}
        }
    }
    Some(css.len())
}

fn pieces(css: &str, within: Range<usize>) -> Vec<Piece> {
    let mut found = Vec::new();
    let (mut at, mut from, mut depth) = (within.start, within.start, 0usize);
    while at < within.end {
        if let Some(end) = past(css, at) {
            at = end;
            continue;
        }
        let c = css[at..].chars().next().expect("inside the text");
        at += c.len_utf8();
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                found.push(Piece::Line(from..at - 1));
                from = at;
            }
            '{' if depth == 0 => {
                let prelude = from..at - 1;
                let body = at..closing(css, at, within.end);
                at = (body.end + 1).min(within.end);
                from = at;
                found.push(Piece::Rule { prelude, body });
            }
            _ => {}
        }
    }
    if from < within.end {
        found.push(Piece::Line(from..within.end));
    }
    found
}

/// Where the block that starts at `from` ends, at its `}`.
fn closing(css: &str, from: usize, end: usize) -> usize {
    let (mut at, mut open) = (from, 1);
    while at < end {
        if let Some(next) = past(css, at) {
            at = next;
            continue;
        }
        let c = css[at..].chars().next().expect("inside the text");
        match c {
            '{' => open += 1,
            '}' => open -= 1,
            _ => {}
        }
        if open == 0 {
            return at;
        }
        at += c.len_utf8();
    }
    end
}

/// The range without the space and comments around what it says.
fn said(css: &str, range: Range<usize>) -> Range<usize> {
    let (mut start, mut end) = (range.start, range.end.min(css.len()));
    loop {
        let text = &css[start..end];
        start += text.len() - text.trim_start().len();
        if !css[start..end].starts_with("/*") {
            break;
        }
        start = past(css, start).map_or(end, |past| past.min(end));
    }
    if let Some(comment) = css[start..end].find("/*") {
        end = start + comment;
    }
    end = start + css[start..end].trim_end().len();
    start..end
}

/// A declaration: its name, and where its value and all of it are.
struct Declaration {
    name: String,
    value: Range<usize>,
    whole: Range<usize>,
}

fn declarations(css: &str, body: &Range<usize>) -> Vec<Declaration> {
    pieces(css, body.clone())
        .into_iter()
        .filter_map(|piece| {
            let Piece::Line(line) = piece else {
                return None;
            };
            let whole = said(css, line);
            let (name, _) = css[whole.clone()].split_once(':')?;
            let value = said(css, whole.start + name.len() + 1..whole.end);
            let name = name.trim();
            // Custom properties tell large letters from small ones.
            let name = if name.starts_with("--") {
                name.to_owned()
            } else {
                name.to_ascii_lowercase()
            };
            Some(Declaration { name, value, whole })
        })
        .collect()
}

/// The rules that hold for the whole page whatever its size or theme, with their selectors.
fn rules(css: &str) -> Vec<(Vec<String>, Range<usize>)> {
    pieces(css, 0..css.len())
        .into_iter()
        .filter_map(|piece| {
            let Piece::Rule { prelude, body } = piece else {
                return None;
            };
            let selector = &css[said(css, prelude)];
            (!selector.starts_with('@')).then(|| {
                let each = selector.split(',').map(|one| one.trim().to_owned());
                (each.collect(), body)
            })
        })
        .collect()
}

fn is_root(selectors: &[String]) -> bool {
    selectors
        .iter()
        .any(|one| one.eq_ignore_ascii_case(":root") || one.eq_ignore_ascii_case("html"))
}

pub fn is_class_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

/// The class a rule is for, when it is for nothing else.
fn only_class(selectors: &[String]) -> Option<&str> {
    let [one] = selectors else { return None };
    one.strip_prefix('.').filter(|name| is_class_name(name))
}

impl Sheet {
    pub fn read(css: &str) -> Self {
        let mut sheet = Self::default();
        for piece in pieces(css, 0..css.len()) {
            let Piece::Line(line) = piece else { continue };
            let line = &css[said(css, line)];
            if let Some(what) = line.strip_prefix("@import") {
                let what = what.trim_start();
                let what = what.strip_prefix("url(").unwrap_or(what);
                let quoted = what.strip_prefix(['"', '\'']);
                let end = if quoted.is_some() {
                    ['"', '\'']
                } else {
                    [')', ' ']
                };
                let name = quoted.unwrap_or(what).split(end).next();
                sheet
                    .imports
                    .extend(name.map(|name| name.trim().to_owned()));
            }
        }
        for (selectors, body) in rules(css) {
            if is_root(&selectors) {
                for declaration in declarations(css, &body) {
                    let Some(name) = declaration.name.strip_prefix("--") else {
                        continue;
                    };
                    let value = css[declaration.value].to_owned();
                    match sheet.tokens.iter_mut().find(|token| token.name == name) {
                        Some(token) => token.value = value,
                        None => sheet.tokens.push(Token {
                            name: name.to_owned(),
                            value,
                        }),
                    }
                }
            } else if let Some(name) = only_class(&selectors) {
                let style = declarations(css, &body)
                    .into_iter()
                    .map(|declaration| (declaration.name, css[declaration.value].to_owned()));
                match sheet.classes.iter_mut().find(|class| class.name == name) {
                    Some(class) => class.style.extend(style),
                    None => sheet.classes.push(Class {
                        name: name.to_owned(),
                        style: style.collect(),
                    }),
                }
            }
        }
        sheet
    }

    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes.iter().find(|class| class.name == name)
    }
}

/// The token a value is, when it is nothing else: `accent` of `var(--accent)`.
pub fn token_of(value: &str) -> Option<&str> {
    let inside = value.trim().strip_prefix("var(")?.strip_suffix(')')?;
    let name = inside.split(',').next()?.trim().strip_prefix("--")?;
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    (!name.is_empty() && name.chars().all(plain)).then_some(name)
}

/// What a value comes to when tokens name each other.
pub fn resolved<'a>(value: &'a str, tokens: &'a [Token]) -> &'a str {
    let mut value = value;
    for _ in 0..8 {
        let next = token_of(value).and_then(|name| tokens.iter().find(|t| t.name == name));
        let Some(token) = next else { break };
        value = &token.value;
    }
    value
}

/// A color a sheet names, as `#rrggbb` or `#rrggbbaa`. `None` for one only a browser can tell,
/// and for what is no color.
pub fn color(value: &str) -> Option<String> {
    let color: svgtypes::Color = value.trim().parse().ok()?;
    let svgtypes::Color {
        red,
        green,
        blue,
        alpha,
    } = color;
    let short = format!("#{red:02x}{green:02x}{blue:02x}");
    Some(match alpha {
        255 => short,
        alpha => format!("{short}{alpha:02x}"),
    })
}

/// What only text has. A rule that sets more than this is for a control.
fn is_of_text(property: &str) -> bool {
    [
        "font",
        "text-",
        "letter-",
        "line-",
        "word-",
        "margin",
        "white-",
        "-webkit-font",
    ]
    .iter()
    .any(|start| property.starts_with(start))
        || property == "color"
        || property == "max-width"
}

/// The parts of a `font` shorthand: weight, size and line height.
fn font_part(font: &str, property: &str) -> Option<String> {
    let mut words = font.split_whitespace();
    let is_size = |word: &str| {
        word.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            && word.contains(|c: char| c.is_ascii_alphabetic() || c == '%')
            || word.starts_with("var(")
            || word.starts_with("clamp(")
    };
    if property == "font-weight" {
        return words
            .take_while(|word| !is_size(word))
            .find(|word| {
                matches!(*word, "bold" | "bolder" | "lighter") || word.parse::<u16>().is_ok()
            })
            .map(str::to_owned);
    }
    let size = words.find(|word| is_size(word))?;
    let (size, line) = match size.split_once('/') {
        Some((size, line)) => (size, Some(line)),
        None => (size, None),
    };
    match property {
        "font-size" => Some(size.to_owned()),
        "line-height" => line.map(str::to_owned),
        _ => None,
    }
}

impl Class {
    /// The property's value here, also when `font` or `background` says it.
    pub fn value(&self, property: &str) -> Option<String> {
        self.style.iter().rev().find_map(|(name, value)| {
            if name == property {
                return Some(value.clone());
            }
            match name.as_str() {
                "font" => font_part(value, property),
                "background" if property == "background-color" && is_one_word(value) => {
                    Some(value.clone())
                }
                _ => None,
            }
        })
    }

    pub fn is_text_style(&self) -> bool {
        self.value("font-size").is_some() && self.style.iter().all(|(name, _)| is_of_text(name))
    }
}

/// Whether a `background` is one color and nothing more.
fn is_one_word(value: &str) -> bool {
    let mut depth = 0usize;
    let split = value.trim().chars().any(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && c.is_whitespace()
    });
    !split && !value.contains("url(") && !value.contains("gradient(")
}

// ---- Writing ---------------------------------------------------------------------------------

/// Gives a token another value.
pub fn set_token(css: &str, name: &str, value: &str) -> Result<String, String> {
    if !is_one_value(value) {
        return Err(format!("This value does not fit {name}."));
    }
    let property = format!("--{name}");
    let place = rules(css)
        .iter()
        .filter(|(selectors, _)| is_root(selectors))
        .flat_map(|(_, body)| declarations(css, body))
        .rfind(|declaration| declaration.name == property)
        .ok_or_else(|| format!("{name} is no longer in the file."))?;
    let mut out = css.to_owned();
    out.replace_range(place.value, value.trim());
    Ok(out)
}

/// Sets properties in the rule of a class; `None` takes one out. A property also takes out the
/// longer ones it covers, such as `padding-left` for `padding`.
pub fn set_class(
    css: &str,
    class: &str,
    changes: &[(String, Option<String>)],
) -> Result<String, String> {
    let mut out = css.to_owned();
    for (property, value) in changes {
        if !is_property(property) || !value.as_deref().is_none_or(is_one_value) {
            return Err(format!("This value does not fit {property}."));
        }
        out = set_one(&out, class, property, value.as_deref())?;
    }
    Ok(out)
}

fn set_one(css: &str, class: &str, property: &str, value: Option<&str>) -> Result<String, String> {
    let bodies: Vec<_> = rules(css)
        .into_iter()
        .filter(|(selectors, _)| only_class(selectors) == Some(class))
        .map(|(_, body)| body)
        .collect();
    let covers = |declaration: &Declaration| {
        let name = &declaration.name;
        let color = property == "background-color"
            && name == "background"
            && is_one_word(&css[declaration.value.clone()]);
        color
            || name == property
            || name
                .strip_prefix(property)
                .is_some_and(|rest| rest.starts_with('-'))
    };
    // The last rule that says it counts, and the last one is where a new value goes.
    let body = bodies
        .iter()
        .rfind(|body| declarations(css, body).iter().any(covers))
        .or(bodies.last())
        .ok_or_else(|| format!(".{class} is no longer in the file."))?;
    let declared = declarations(css, body);
    let place = declared
        .iter()
        .rposition(|one| covers(one) && (one.name == property || one.name == "background"));
    let mut out = css.to_owned();
    // From the end, so what comes before keeps its place.
    for (at, one) in declared.iter().enumerate().rev() {
        if !covers(one) {
            continue;
        }
        match value {
            Some(value) if place == Some(at) => {
                out.replace_range(one.value.clone(), value.trim());
            }
            _ => out.replace_range(with_its_line(css, &one.whole, body), ""),
        }
    }
    if let (Some(value), None) = (value, place) {
        let text = format!("{property}: {}", value.trim());
        // What went out lay in the body, which is that much shorter now.
        let body = body.start..body.end - (css.len() - out.len());
        out = with_line(&out, &body, &text);
    }
    Ok(out)
}

/// A declaration with its `;` and the line it leaves empty.
fn with_its_line(css: &str, whole: &Range<usize>, body: &Range<usize>) -> Range<usize> {
    let rest = &css[whole.end..body.end];
    let after = rest.trim_start();
    let mut end = whole.end;
    if after.starts_with(';') {
        end += rest.len() - after.len() + 1;
    }
    let before = &css[body.start..whole.start];
    let start = body.start + before.trim_end_matches([' ', '\t']).len();
    let rest = css[end..body.end].trim_start_matches([' ', '\t']);
    if css[body.start..start].ends_with('\n') && rest.starts_with('\n') {
        return start - 1..body.end - rest.len();
    }
    start..end
}

/// The sheet with one more declaration at the end of a rule, written as the ones before it are.
fn with_line(css: &str, body: &Range<usize>, text: &str) -> String {
    let inside = &css[body.clone()];
    let last = declarations(css, body).pop();
    let kept = inside.trim_end();
    let at = body.start + kept.len();
    let semicolon = match &last {
        Some(last) if !css[last.whole.end..at].contains(';') => ";",
        _ => "",
    };
    let line = if inside.contains('\n') {
        let indent = last.as_ref().map_or("  ", |last| {
            let line = css[..last.whole.start].rfind('\n').map_or(0, |nl| nl + 1);
            let lead = &css[line..last.whole.start];
            if lead.trim().is_empty() { lead } else { "  " }
        });
        format!("\n{indent}{text};")
    } else {
        format!(" {text};")
    };
    // A rule on one line has a space before its end.
    let end = match (inside.contains('\n'), &inside[kept.len()..]) {
        (false, "") => " ",
        _ => "",
    };
    match last {
        // A comment after the last declaration is no place for its `;`.
        Some(last) if !semicolon.is_empty() => format!(
            "{}{semicolon}{}{line}{end}{}",
            &css[..last.whole.end],
            &css[last.whole.end..at],
            &css[at..]
        ),
        _ => format!("{}{line}{end}{}", &css[..at], &css[at..]),
    }
}

// ---- Links -----------------------------------------------------------------------------------

/// Where `href` leads from the file at `from`, as a path from the root of My Space. `None` when it
/// leads out of it.
pub fn resolve(from: &str, href: &str) -> Option<String> {
    let href = href.split(['?', '#']).next()?.trim();
    let scheme = href
        .split(['/', '.'])
        .next()
        .is_some_and(|s| s.contains(':'));
    if href.is_empty() || href.starts_with("//") || scheme {
        return None;
    }
    let mut parts: Vec<String> = match href.strip_prefix('/') {
        Some(_) => Vec::new(),
        None => from.split('/').map(str::to_owned).collect(),
    };
    if !href.starts_with('/') {
        parts.pop();
    }
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(percent_decoded(part)),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten();
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// A stylesheet or script a frame links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// As the frame writes it. [`resolve`] gives the file.
    pub href: String,
    /// The tag that links it.
    pub tag: String,
    /// A stylesheet; otherwise a script.
    pub sheet: bool,
}

/// What a page links, each tag as it is written.
pub(super) fn links(source: &str, doc: &Doc) -> Vec<Link> {
    let mut found = Vec::new();
    for (ix, element) in doc.elements.iter().enumerate() {
        let sheet = element.tag == "link";
        let href = match element.tag.as_str() {
            "link" => doc.attr(ix, "href").filter(|_| {
                let rel = doc.attr(ix, "rel").unwrap_or_default();
                let mut rel = rel.split_whitespace();
                rel.any(|word| word.eq_ignore_ascii_case("stylesheet"))
            }),
            "script" => doc.attr(ix, "src"),
            _ => None,
        };
        let span = element.span;
        let end = if sheet { span.open_end } else { span.stop };
        if let (Some(href), Some(tag)) = (href, source.get(span.start..end)) {
            found.push(Link {
                href: href.to_owned(),
                tag: tag.to_owned(),
                sheet,
            });
        }
    }
    found
}

/// The tags a new frame takes over from the frames beside it, given by path and links: what two of
/// them link, or the stylesheets of an only one.
pub fn common_links(frames: &[(&str, &[Link])]) -> Vec<String> {
    let files: Vec<Vec<(String, &Link)>> = frames
        .iter()
        .map(|(path, links)| {
            let mut files: Vec<(String, &Link)> = Vec::new();
            for link in links.iter() {
                files.extend(resolve(path, &link.href).map(|file| (file, link)));
            }
            files.dedup_by(|a, b| a.0 == b.0);
            files
        })
        .collect();
    let linked = files.iter().filter(|links| !links.is_empty()).count();
    let mut taken: Vec<&str> = Vec::new();
    let mut tags = Vec::new();
    for (file, link) in files.iter().flatten() {
        let holds = |links: &&Vec<(String, &Link)>| links.iter().any(|(one, _)| one == file);
        let shared = files.iter().filter(holds).count() > 1;
        if (shared || linked == 1 && link.sheet) && !taken.contains(&file.as_str()) {
            taken.push(file);
            tags.push(link.tag.clone());
        }
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::super::{FrameKind, parse_frame};
    use super::*;

    const CSS: &str = "/* Design: {not a rule} */
@import url(\"type.css\");
:root {
  --accent: #4f46e5; /* the one color; of buttons */
  --ink: rgb(17 24 39);
  --on-accent: var(--paper);
  --paper: white;
  --sans: \"Inter; Display\", system-ui;
  --radius: 12px
}
@media (prefers-color-scheme: dark) { :root { --accent: #fff; } }
.title { font: 700 28px/1.2 var(--sans); color: var(--ink); margin: 0 }
.body {
  font-size: 16px;
  line-height: 1.5;
}
.button {
  background: var(--accent);
  color: var(--on-accent);
  padding: 10px 16px;
  padding-left: 20px;
  &:hover { background: black; }
}
.button:hover { opacity: .9; }
.card, .panel { padding: 24px; }
.button { border-radius: var(--radius) }
";

    #[test]
    fn a_sheet_gives_its_names_and_classes() {
        let sheet = Sheet::read(CSS);
        let tokens: Vec<_> = sheet
            .tokens
            .iter()
            .map(|token| (token.name.as_str(), token.value.as_str()))
            .collect();
        assert_eq!(
            tokens,
            [
                ("accent", "#4f46e5"),
                ("ink", "rgb(17 24 39)"),
                ("on-accent", "var(--paper)"),
                ("paper", "white"),
                ("sans", "\"Inter; Display\", system-ui"),
                ("radius", "12px"),
            ]
        );
        assert_eq!(sheet.imports, ["type.css"]);
        let names: Vec<_> = sheet
            .classes
            .iter()
            .map(|class| class.name.as_str())
            .collect();
        assert_eq!(names, ["title", "body", "button"]);
        let styles: Vec<_> = sheet.classes.iter().map(Class::is_text_style).collect();
        assert_eq!(styles, [true, true, false]);
        let title = sheet.class("title").unwrap();
        let value = |class: &Class, name: &str| class.value(name).unwrap_or_default();
        assert_eq!(value(title, "font-size"), "28px");
        assert_eq!(value(title, "font-weight"), "700");
        assert_eq!(value(title, "line-height"), "1.2");
        let button = sheet.class("button").unwrap();
        assert_eq!(value(button, "background-color"), "var(--accent)");
        assert_eq!(value(button, "border-radius"), "var(--radius)");
    }

    #[test]
    fn token_resolution_distinguishes_colors_from_other_values_and_breaks_cycles() {
        let sheet = Sheet::read(CSS);
        let shown = |name: &str| {
            let token = sheet
                .tokens
                .iter()
                .find(|token| token.name == name)
                .unwrap();
            color(resolved(&token.value, &sheet.tokens))
        };
        assert_eq!(shown("accent").as_deref(), Some("#4f46e5"));
        assert_eq!(shown("ink").as_deref(), Some("#111827"));
        assert_eq!(
            shown("on-accent").as_deref(),
            Some("#ffffff"),
            "a name of a name"
        );
        assert_eq!(shown("radius"), None);
        assert_eq!(shown("sans"), None);
        assert_eq!(color("#0f08").as_deref(), Some("#00ff0088"));
        assert_eq!(token_of("var( --a-b, red )"), Some("a-b"));
        assert_eq!(token_of("calc(var(--a) * 2)"), None);
        // Names that lead to each other end.
        let ring = Sheet::read(":root{--a:var(--b);--b:var(--a)}");
        assert_eq!(color(resolved("var(--a)", &ring.tokens)), None);
    }

    #[test]
    fn a_token_changes_where_it_counts_and_nothing_else_does() {
        let out = set_token(CSS, "accent", "#e11d48").unwrap();
        assert_eq!(out, CSS.replace("--accent: #4f46e5;", "--accent: #e11d48;"));
        let out = set_token(CSS, "radius", " 8px ").unwrap();
        assert_eq!(out, CSS.replace("--radius: 12px", "--radius: 8px"));
        assert!(set_token(CSS, "gone", "1px").is_err());
        for bad in ["red; } body { display: none", "", "url(", "a\nb"] {
            assert!(set_token(CSS, "accent", bad).is_err(), "{bad}");
        }
    }

    fn set(css: &str, class: &str, property: &str, value: Option<&str>) -> String {
        let change = (property.to_owned(), value.map(str::to_owned));
        set_class(css, class, &[change]).unwrap()
    }

    #[test]
    fn set_class_updates_and_removes_declarations_preserving_formatting() {
        assert_eq!(
            set(CSS, "button", "background-color", Some("#111")),
            CSS.replace("background: var(--accent)", "background: #111"),
        );
        assert_eq!(
            set(CSS, "button", "padding", Some("12px")),
            CSS.replace(
                "padding: 10px 16px;\n  padding-left: 20px;",
                "padding: 12px;"
            ),
            "a longer property it covers goes"
        );
        assert_eq!(
            set(CSS, "button", "border-radius", Some("4px")),
            CSS.replace("border-radius: var(--radius)", "border-radius: 4px"),
        );
        assert_eq!(
            set(CSS, "button", "opacity", Some("0.5")),
            CSS.replace(
                "border-radius: var(--radius) }",
                "border-radius: var(--radius); opacity: 0.5; }"
            ),
        );
        assert_eq!(
            set(CSS, "body", "color", Some("var(--ink)")),
            CSS.replace(
                "line-height: 1.5;\n",
                "line-height: 1.5;\n  color: var(--ink);\n"
            ),
        );
        assert_eq!(
            set(CSS, "title", "font-size", Some("32px")),
            CSS.replace("margin: 0 }", "margin: 0; font-size: 32px; }"),
        );
        assert_eq!(
            set(CSS, "body", "line-height", None),
            CSS.replace("\n  line-height: 1.5;", ""),
        );
        assert_eq!(set(".a{}", "a", "color", Some("red")), ".a{ color: red; }");
        assert_eq!(
            set(".a {\n\tcolor: red /* now */\n}", "a", "gap", Some("1px")),
            ".a {\n\tcolor: red; /* now */\n\tgap: 1px;\n}"
        );
        assert!(set_class(CSS, "gone", &[("color".into(), Some("red".into()))]).is_err());
        assert!(
            set_class(CSS, "card", &[("color".into(), None)]).is_err(),
            "shares its rule"
        );
        assert!(set_class(CSS, "body", &[("color".into(), Some("red}".into()))]).is_err());
    }

    #[test]
    fn a_sheet_broken_anywhere_is_read_without_harm() {
        for end in 0..=CSS.len() {
            let Some(part) = CSS.get(..end) else { continue };
            let sheet = Sheet::read(part);
            for class in &sheet.classes {
                let _ = set_class(part, &class.name, &[("color".into(), Some("red".into()))]);
            }
            for token in &sheet.tokens {
                let _ = set_token(part, &token.name, "1px");
            }
        }
        for odd in [
            "}}}",
            "{",
            ".a{b",
            "\\",
            "/*",
            "'",
            ":root{--a",
            ".a{;;:;}",
            "é{ü:ö}",
        ] {
            Sheet::read(odd);
        }
    }

    #[test]
    fn links_lead_to_files_of_the_space() {
        let from = "Shop/App.canvas/Home/Login.html";
        let source = "<head><link rel=\"stylesheet\" href=\"../../design/styles.css?v=2\">
<link rel=icon href=a.png><link rel='preload stylesheet' href='/Brand%20kit/type.css'>
<link rel=stylesheet href=https://example.com/a.css><script src=\"../../design/parts.js\"></script>
<script src=\"//cdn/x.js\"></script><script>let a</script></head>";
        let found = parse_frame(source, FrameKind::Html).links;
        let files: Vec<_> = found.iter().map(|link| resolve(from, &link.href)).collect();
        let file = |file: &str| Some(file.to_owned());
        assert_eq!(
            files,
            [
                file("Shop/design/styles.css"),
                file("Brand kit/type.css"),
                None,
                file("Shop/design/parts.js"),
                None
            ]
        );
        assert_eq!(
            found[3].tag,
            "<script src=\"../../design/parts.js\"></script>"
        );
        assert!(found[0].sheet && !found[3].sheet);
        assert!(parse_frame(source, FrameKind::Svg).links.is_empty());
        assert_eq!(
            resolve("a/b.html", "../../../c.css").as_deref(),
            Some("c.css")
        );
        assert_eq!(resolve("a/b.html", "data:text/css,x"), None);
        assert_eq!(resolve("a/b.html", "#top"), None);
    }

    #[test]
    fn a_new_frame_takes_over_what_the_others_share() {
        let frame = |source: &str| parse_frame(source, FrameKind::Html).links;
        let sheet = "<link rel=\"stylesheet\" href=\"styles.css\">";
        let parts = "<script src=\"parts.js\"></script>";
        let own = "<script src=\"home.js\"></script>";
        let home = frame(&format!("{sheet}{parts}{own}"));
        let home = ("A.canvas/Home.html", home.as_slice());
        assert_eq!(common_links(&[home]), [sheet]);
        let plan = frame(&format!("{parts}{sheet}"));
        let plan = ("A.canvas/Plan.html", plan.as_slice());
        assert_eq!(
            common_links(&[home, plan, ("A.canvas/New.html", &[])]),
            [sheet, parts]
        );
        assert!(common_links(&[("A.canvas/New.html", &[])]).is_empty());
    }
}
