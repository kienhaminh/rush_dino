//! Components: the markup a shared script draws with, in its template literals. An element there
//! is one for every frame that loads the script. It gets a name like the elements of a frame, so
//! the board picks and edits it the same way, and the edit goes into the script.
use std::ops::Range;

use super::board::Edit;
use super::{Doc, FrameKind, markup, tokenize};

/// The names of a script's elements start this far apart, so a name tells which script it is of,
/// and those of a frame's own elements stay below them all.
pub const APART: usize = 1_000_000;

/// Stand in for `${…}` while the markup around them is read and changed.
const HOLES: Range<u32> = 0xE000..0xF8FF;

/// A template literal, between its backticks.
struct Template {
    range: Range<usize>,
    /// Its `${…}`, whole.
    holes: Vec<Range<usize>>,
}

enum In {
    Code { open: usize },
    Template(Template),
}

/// The end of a quoted string or a regular expression that starts at `at`.
fn past_quoted(js: &str, at: usize) -> usize {
    let quote = js.as_bytes()[at];
    let (mut skip, mut set) = (false, false);
    for (i, b) in js.bytes().enumerate().skip(at + 1) {
        if std::mem::take(&mut skip) {
            continue;
        }
        match b {
            b'\\' => skip = true,
            b'\n' => return i,
            b'[' if quote == b'/' => set = true,
            b']' => set = false,
            b if b == quote && !set => return i + 1,
            _ => {}
        }
    }
    js.len()
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 0x80
}

/// Every template literal of a script, in the order they start; one may lie inside another's
/// `${…}`.
fn templates(js: &str) -> Vec<Template> {
    let bytes = js.as_bytes();
    let mut found = Vec::new();
    let mut inside = vec![In::Code { open: 0 }];
    let mut at = 0;
    // After a value `/` divides; elsewhere it starts a regular expression.
    let mut value = false;
    while at < bytes.len() {
        let deep = inside.len() > 1;
        let b = bytes[at];
        match inside.last_mut().expect("never empty") {
            In::Template(template) => match b {
                b'\\' => at += 1,
                b'`' => {
                    template.range.end = at;
                    if let Some(In::Template(template)) = inside.pop() {
                        found.push(template);
                    }
                    value = true;
                }
                b'$' if bytes.get(at + 1) == Some(&b'{') => {
                    template.holes.push(at..at);
                    inside.push(In::Code { open: 0 });
                    value = false;
                    at += 1;
                }
                _ => {}
            },
            In::Code { open } => match b {
                b'/' if bytes.get(at + 1) == Some(&b'/') => {
                    at = js[at..].find('\n').map_or(js.len(), |end| at + end);
                    continue;
                }
                b'/' if bytes.get(at + 1) == Some(&b'*') => {
                    at = js[at + 2..].find("*/").map_or(js.len(), |end| at + end + 4);
                    continue;
                }
                b'"' | b'\'' => {
                    at = past_quoted(js, at);
                    value = true;
                    continue;
                }
                b'/' if !value => {
                    at = past_quoted(js, at);
                    value = true;
                    continue;
                }
                b'`' => inside.push(In::Template(Template {
                    range: at + 1..at + 1,
                    holes: Vec::new(),
                })),
                b'{' => {
                    *open += 1;
                    value = false;
                }
                b'}' if *open == 0 && deep => {
                    inside.pop();
                    if let Some(In::Template(template)) = inside.last_mut()
                        && let Some(hole) = template.holes.last_mut()
                    {
                        hole.end = at + 1;
                    }
                }
                b'}' => {
                    *open = open.saturating_sub(1);
                    value = false;
                }
                b')' | b']' => value = true,
                b if is_word(b) => {
                    let end = bytes[at..].iter().position(|b| !is_word(*b));
                    let end = end.map_or(js.len(), |len| at + len);
                    value = !matches!(
                        &js[at..end],
                        "return"
                            | "typeof"
                            | "case"
                            | "in"
                            | "of"
                            | "delete"
                            | "void"
                            | "throw"
                            | "new"
                            | "else"
                            | "do"
                            | "instanceof"
                            | "await"
                            | "yield"
                    );
                    at = end;
                    continue;
                }
                b if b.is_ascii_whitespace() => {}
                _ => value = false,
            },
        }
        at += 1;
    }
    found.sort_by_key(|template| template.range.start);
    found
}

/// A template that holds markup, read.
struct Part {
    range: Range<usize>,
    /// The markup with one character for each `${…}`.
    text: String,
    holes: Vec<String>,
    doc: Doc,
    /// The name of its first element.
    first: usize,
}

fn parts(js: &str) -> Vec<Part> {
    let mut first = 0;
    let mut found = Vec::new();
    for Template { range, holes } in templates(js) {
        let raw = &js[range.clone()];
        let start = raw.trim_start();
        let markup =
            start.starts_with('<') && start[1..].starts_with(|c: char| c.is_ascii_alphabetic());
        let taken = |c: char| HOLES.contains(&u32::from(c));
        if !markup || raw.contains(taken) || holes.len() > HOLES.len() {
            continue;
        }
        let mut text = String::with_capacity(raw.len());
        let mut from = range.start;
        for (hole, name) in holes.iter().zip(HOLES) {
            text.push_str(&js[from..hole.start]);
            text.extend(char::from_u32(name));
            from = hole.end;
        }
        text.push_str(&js[from..range.end]);
        let doc = tokenize(&text, false);
        let count = doc.elements.len();
        found.push(Part {
            range,
            text,
            holes: holes.into_iter().map(|hole| js[hole].to_owned()).collect(),
            doc,
            first,
        });
        first += count;
    }
    found
}

impl Part {
    fn holds(&self, node: usize) -> bool {
        (self.first..self.first + self.doc.elements.len()).contains(&node)
    }

    /// `text` with its `${…}` back in it.
    fn filled(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            let hole = u32::from(c).checked_sub(HOLES.start);
            match hole.and_then(|hole| self.holes.get(hole as usize)) {
                Some(hole) => out.push_str(hole),
                None => out.push(c),
            }
        }
        out
    }

    fn put(&self, js: &str, text: &str) -> String {
        let Range { start, end } = self.range;
        format!("{}{}{}", &js[..start], self.filled(text), &js[end..])
    }
}

/// The script as frames load it: the elements of its markup named from `base` on.
pub fn named(js: &str, base: usize) -> String {
    let mut out = js.to_owned();
    let mut edits: Vec<(usize, String)> = Vec::new();
    for part in parts(js) {
        for (node, element) in part.doc.elements.iter().enumerate() {
            if super::SKIPPED.contains(&element.tag.as_str()) {
                continue;
            }
            let name_end = element.span.start + 1 + element.tag.len();
            let at = part.range.start + part.filled(&part.text[..name_end]).len();
            let name = base + part.first + node;
            edits.push((at, format!(" {}=\"{name}\"", markup::NODE_ATTR)));
        }
    }
    // The last one first, so the others stay where they were read. A template inside another's
    // `${…}` lies between the elements of that.
    edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (at, name) in edits {
        out.insert_str(at, &name);
    }
    out
}

/// Whether the script draws anything the board can name.
pub fn draws(js: &str) -> bool {
    !parts(js).is_empty()
}

/// How many elements the script draws, which their names count.
pub fn count(js: &str) -> usize {
    parts(js).iter().map(|part| part.doc.elements.len()).sum()
}

const GONE: &str = "This element is no longer in the script.";

/// The script with one element's markup changed.
pub fn edit(
    js: &str,
    node: usize,
    change: impl FnOnce(&str, usize) -> Result<String, String>,
) -> Result<String, String> {
    let parts = parts(js);
    let part = parts.iter().find(|part| part.holds(node)).ok_or(GONE)?;
    Ok(part.put(js, &change(&part.text, node - part.first)?))
}

/// The script with what the board did to its elements in it, and the new name of one that changed
/// its place.
pub fn apply(js: &str, edit: &Edit) -> Result<(String, Option<usize>), String> {
    let nodes: Vec<_> = edit.nodes().collect();
    let parts = parts(js);
    let first = nodes.first().ok_or(GONE)?;
    let part = parts.iter().find(|part| part.holds(*first)).ok_or(GONE)?;
    if !nodes.iter().all(|node| part.holds(*node)) {
        return Err("This would move the element out of its component.".into());
    }
    let mut own = edit.renamed(|node| node - part.first);
    for change in &mut own.changes {
        let written = change.style.values().chain(change.attrs.values()).flatten();
        if written.into_iter().any(|value| value.contains(['`', '$'])) {
            return Err("This value does not fit a script.".into());
        }
        if let Some(text) = &mut change.text {
            text.now = escaped(&text.now);
            text.was = text.was.as_deref().map(escaped);
        }
    }
    let (text, moved) = own.apply(&part.text, FrameKind::Html)?;
    Ok((part.put(js, &text), moved.map(|node| node + part.first)))
}

/// Text as a template literal holds it.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
}

/// The element's first and last line in the script.
pub fn lines(js: &str, node: usize) -> Option<(usize, usize)> {
    let parts = parts(js);
    let part = parts.iter().find(|part| part.holds(node))?;
    let span = part.doc.elements[node - part.first].span;
    let line = |at: usize| {
        let before = &js[..part.range.start + part.filled(part.text.get(..at)?).len()];
        Some(before.matches('\n').count() + 1)
    };
    Some((line(span.start)?, line(span.stop)?))
}

#[cfg(test)]
mod tests {
    use super::super::board::{Change, Order};
    use super::super::markup::TextEdit;
    use super::*;

    const JS: &str = r#"// A nav for every screen: `not a template`
const half = 4 / 2, odd = /[/`]/.test("`"), more = half / 2;
const icon = (name) => `icon-${name}`;
customElements.define("app-nav", class extends HTMLElement {
  connectedCallback() {
    const at = this.getAttribute("at") || "";
    this.innerHTML = `
      <nav class="nav">
        <a href="Home.html" class="${at === "home" ? "on" : ""}">Home</a>
        <a href="Plan.html">Plan</a>
        ${["a", "b"].map((name) => { const { x } = {}; return `<b>${name}</b><i>new</i>`; }).join("")}
        <span>${at} now</span>
      </nav>`;
  }
});
"#;

    fn change(node: usize) -> Change {
        serde_json::from_value(serde_json::json!({ "node": node })).unwrap()
    }

    fn made(changes: Vec<Change>, order: Option<Order>) -> Result<(String, Option<usize>), String> {
        let edit = Edit {
            path: String::new(),
            rev: 1,
            changes,
            order,
        };
        apply(JS, &edit)
    }

    fn written(node: usize, was: &str, now: &str) -> Change {
        Change {
            text: Some(TextEdit {
                was: Some(was.into()),
                now: now.into(),
                ..TextEdit::default()
            }),
            ..change(node)
        }
    }

    #[test]
    fn the_elements_of_a_script_are_named_and_nothing_else_changes() {
        let out = named(JS, 2 * APART);
        for named in [
            "<nav data-rd=\"2000000\" class=\"nav\">",
            "<a data-rd=\"2000001\" href=\"Home.html\" class=\"${at === \"home\" ? \"on\" : \"\"}\">",
            "<span data-rd=\"2000003\">${at} now</span>",
            "`<b data-rd=\"2000004\">${name}</b><i data-rd=\"2000005\">new</i>`",
        ] {
            assert!(out.contains(named), "{named} in {out}");
        }
        let mut plain = out;
        while let Some(at) = plain.find(" data-rd=\"") {
            let end = at + 10 + plain[at + 10..].find('"').unwrap() + 1;
            plain.replace_range(at..end, "");
        }
        assert_eq!(plain, JS);
        assert!(draws(JS) && !draws("const a = `icon-${b}`; const c = '<p>no</p>';"));
    }

    #[test]
    fn an_edit_goes_into_the_script() {
        let (out, _) = made(vec![written(2, "Plan", "Plans `$` ${x} \\")], None).unwrap();
        assert_eq!(out, JS.replace(">Plan<", ">Plans \\`$\\` \\${x} \\\\<"));
        let (out, _) = made(vec![written(5, "new", "just in")], None).unwrap();
        assert_eq!(out, JS.replace("<i>new</i>", "<i>just in</i>"));
        let mut red = change(1);
        red.style
            .insert("color".into(), Some("var(--accent)".into()));
        let (out, _) = made(vec![red], None).unwrap();
        assert_eq!(
            out,
            JS.replace(
                "<a href=\"Home.html\"",
                "<a style=\"color: var(--accent)\" href=\"Home.html\""
            )
        );
        let order = Order {
            node: 2,
            beside: 1,
            after: false,
        };
        let (out, moved) = made(Vec::new(), Some(order)).unwrap();
        assert_eq!(moved, Some(1));
        assert!(out.find("Plan.html").unwrap() < out.find("Home.html").unwrap());
        assert!(out.contains("class=\"${at === \"home\" ? \"on\" : \"\"}\""));
        let out = edit(JS, 3, |text, node| {
            markup::delete(text, FrameKind::Html, node)
        })
        .unwrap();
        assert_eq!(out, JS.replace("        <span>${at} now</span>\n", ""));
        assert_eq!(lines(JS, 2), Some((10, 10)));
        assert_eq!(lines(JS, 3), Some((12, 12)));
        assert_eq!(lines(JS, 0), Some((8, 13)));
    }

    // Failure case: text the script puts together is written over with what one frame showed.
    #[test]
    fn apply_rejects_dynamic_template_text_unsafe_styles_and_cross_template_moves() {
        assert!(made(vec![written(3, "home now", "here")], None).is_err());
        assert!(made(vec![written(4, "a", "b")], None).is_err());
        assert!(made(vec![change(99)], None).is_err());
        let mut odd = change(1);
        odd.style.insert("color".into(), Some("`".into()));
        assert!(made(vec![odd], None).is_err());
        let out = Order {
            node: 1,
            beside: 4,
            after: true,
        };
        assert!(
            made(Vec::new(), Some(out)).is_err(),
            "into another template"
        );
    }

    #[test]
    fn a_script_cut_anywhere_is_read_without_harm() {
        for end in (0..=JS.len()).filter(|&end| end <= 16 || end + 16 >= JS.len() || end % 7 == 0) {
            let Some(part) = JS.get(..end) else { continue };
            named(part, APART);
            lines(part, 1);
        }
        for odd in [
            "`${`${`",
            "}`<a>`}",
            "/",
            "`\\",
            "'\n`<p>`",
            "`<é>${ü}`",
            "a = b /`<p>`/ 1",
        ] {
            named(odd, APART);
        }
    }
}
