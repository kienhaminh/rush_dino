//! A page as one file that runs in any browser. The files of My Space it loads are put into it,
//! those its markup and styles name as well as those its scripts ask for, and so is what it kept.
//! It reaches no network there either.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use super::package::escaped;
use crate::models::canvas::markup::attributes;
use crate::models::canvas::shared::resolve;
use crate::models::canvas::{Span, decode_entities, tokenize};

const ALONE: &str = include_str!("../../runtime/sandbox/alone.js");
const PAGE: &str = include_str!("../../runtime/sandbox/page.js");
/// What the page may do, as in the app: run its own scripts and load what is in it.
const POLICY: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' data: blob:; \
style-src 'unsafe-inline' data:; img-src data: blob:; font-src data:; media-src data: blob:; \
connect-src data: blob:; worker-src blob:; base-uri 'none'; form-action 'none'";
/// A page that loads more than this is no file to send.
const LARGEST: usize = 64 * 1024 * 1024;
/// Scripts import each other by these names, which the page's import map leads to the files.
const MODULE: &str = "rush-file/";
/// A name in a script longer than this names no file.
const LONGEST_NAME: usize = 200;

/// Reads a file a page may load, by its path in My Space, with its type.
pub type Read<'a> = dyn Fn(&str) -> Option<(Vec<u8>, &'static str)> + 'a;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alone {
    pub text: String,
    /// Files its markup and styles name that it goes without, as they are written there.
    pub missing: Vec<String>,
}

/// Puts all that the page at `page` needs into its `text`. `kept` is what it keeps, by key, and
/// `asked` the files it asked for while it ran.
pub fn alone(
    page: &str,
    text: &str,
    kept: &BTreeMap<String, String>,
    asked: &[String],
    read: &Read,
) -> Result<Alone, String> {
    let mut packer = Packer::new(page, read);
    let (mut edits, map) = packer.markup(text, false);
    for file in asked {
        if !packer.placed.contains(file) && !packer.modules.contains_key(file) {
            packer.named.insert(file.clone());
        }
    }
    let mut files = Map::new();
    for path in std::mem::take(&mut packer.named) {
        if let Some(address) = packer.data(&path) {
            files.insert(relative(page, &path), address.into());
        }
    }
    let given = json!({
        "files": files,
        "root": "../".repeat(page.matches('/').count()),
        "kept": kept,
        "name": format!("rushdino-page-{}", uuid::Uuid::new_v4()),
    });
    let mut start = format!(
        "<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" \
         content=\"{POLICY}\">\n<script>\n{}\n{PAGE}\ndelete window.webkit;\n</script>\n",
        ALONE.replace("\"%GIVEN%\"", &in_script(&given)),
    );
    if map.is_none() && !packer.modules.is_empty() {
        let map = packer.import_map(Value::Null);
        start.push_str(&format!(
            "<script type=\"importmap\">{}</script>\n",
            in_script(&map)
        ));
    }
    if let Some((place, own)) = map {
        edits.push((place, in_script(&packer.import_map(own))));
    }
    edits.push((start_of(text), start));
    packer.finish(text, edits)
}

/// Puts the pictures, styles and fonts that the drawing (SVG) at `path` names into its `text`.
pub fn drawing(path: &str, text: &str, read: &Read) -> Result<Alone, String> {
    let mut packer = Packer::new(path, read);
    let (edits, _) = packer.markup(text, true);
    packer.finish(text, edits)
}

type Edit = (Range<usize>, String);

struct Packer<'a> {
    page: &'a str,
    read: &'a Read<'a>,
    files: BTreeMap<String, Option<(Vec<u8>, &'static str)>>,
    /// Files put where the markup or a style names them.
    placed: BTreeSet<String>,
    /// Files a script names.
    named: BTreeSet<String>,
    /// Scripts others import, each as it is put into the page.
    modules: BTreeMap<String, Option<String>>,
    missing: Vec<String>,
    /// The styles being read, which import each other.
    open: Vec<String>,
    size: usize,
}

impl<'a> Packer<'a> {
    fn new(page: &'a str, read: &'a Read<'a>) -> Self {
        Self {
            page,
            read,
            files: BTreeMap::new(),
            placed: BTreeSet::new(),
            named: BTreeSet::new(),
            modules: BTreeMap::new(),
            missing: Vec::new(),
            open: Vec::new(),
            size: 0,
        }
    }

    /// `text` with what changes in it.
    fn finish(self, text: &str, mut edits: Vec<Edit>) -> Result<Alone, String> {
        if self.size > LARGEST {
            return Err(format!(
                "the files it loads are over {} MB",
                LARGEST / 1024 / 1024
            ));
        }
        edits.sort_by_key(|(place, _)| (place.start, place.end));
        let mut out = String::with_capacity(text.len() + self.size);
        let mut at = 0;
        for (place, new) in edits {
            if place.start < at {
                continue;
            }
            out.push_str(&text[at..place.start]);
            out.push_str(&new);
            at = place.end;
        }
        out.push_str(&text[at..]);
        Ok(Alone {
            text: out,
            missing: self.missing,
        })
    }

    /// What to change in the page or `drawing`, and the page's own import map with its place.
    fn markup(&mut self, text: &str, drawing: bool) -> (Vec<Edit>, Option<(Range<usize>, Value)>) {
        let doc = tokenize(text, drawing);
        let page = self.page.to_owned();
        let mut edits = Vec::new();
        let mut map = None;
        for (ix, element) in doc.elements.iter().enumerate() {
            let inside = || {
                let Span { open_end, stop, .. } = element.span;
                let end = text[open_end..stop].rfind("</").map(|at| open_end + at);
                open_end..end.unwrap_or(stop)
            };
            let tag = element.tag.as_str();
            let kind = doc.attr(ix, "type").unwrap_or_default().trim().to_owned();
            match tag {
                "style" => edits.push((inside(), self.style(&page, &text[inside()]))),
                "script" if kind.eq_ignore_ascii_case("importmap") => {
                    let own = serde_json::from_str(&text[inside()]).unwrap_or(Value::Null);
                    map = Some((inside(), own));
                }
                "script" if !drawing && doc.attr(ix, "src").is_none() => {
                    edits.push((inside(), self.script(&page, &text[inside()])));
                }
                _ => {}
            }
            let shown = match tag {
                "link" => {
                    let rel = doc.attr(ix, "rel").unwrap_or_default().to_ascii_lowercase();
                    rel.split_ascii_whitespace()
                        .any(|rel| matches!(rel, "stylesheet" | "icon" | "apple-touch-icon"))
                }
                _ => true,
            };
            for attribute in attributes(text, element.span) {
                let Some(place) = attribute.value.clone() else {
                    continue;
                };
                let value = decode_entities(&text[place.clone()]);
                let new = match (tag, attribute.name.as_str()) {
                    ("link", "href") if shown => self.address(&page, &value),
                    (
                        "img" | "source" | "script" | "input" | "embed" | "video" | "audio",
                        "src",
                    )
                    | ("video", "poster")
                    | ("image" | "feimage", "href" | "xlink:href") => self.address(&page, &value),
                    ("img" | "source", "srcset") => Some(self.choices(&page, &value)),
                    (_, "style") if value.contains("url(") => Some(self.style(&page, &value)),
                    _ => None,
                };
                if let Some(new) = new.filter(|new| *new != value) {
                    let new = format!("{}=\"{}\"", attribute.name, escaped(&new));
                    edits.push((attribute.whole.clone(), new));
                }
            }
        }
        (edits, map)
    }

    fn file(&mut self, path: &str) -> Option<&(Vec<u8>, &'static str)> {
        let read = self.read;
        self.files
            .entry(path.to_owned())
            .or_insert_with(|| read(path))
            .as_ref()
    }

    /// The file `href` names in the file at `from`, as an address that holds it. `None` leaves
    /// what is written there.
    fn address(&mut self, from: &str, href: &str) -> Option<String> {
        let path = resolve(from, href)?;
        let Some(mut address) = self.data(&path) else {
            if !self.missing.iter().any(|one| one == href) {
                self.missing.push(href.to_owned());
            }
            return None;
        };
        self.placed.insert(path);
        if let Some((_, part)) = href.split_once('#') {
            address.push('#');
            address.push_str(part);
        }
        Some(address)
    }

    /// The file at `path` as an address. A style or a script comes with what it loads itself.
    fn data(&mut self, path: &str) -> Option<String> {
        let (bytes, kind) = self.file(path)?.clone();
        // Styles that import each other are in the page already.
        if self.open.iter().any(|open| open == path) {
            return Some("data:text/css,".to_owned());
        }
        let text = || String::from_utf8(bytes.clone()).ok();
        let written = if kind.starts_with("text/css") {
            self.open.push(path.to_owned());
            let style = text().map(|text| self.style(path, &text));
            self.open.pop();
            style
        } else if kind.starts_with("text/javascript") {
            text().map(|text| self.script(path, &text))
        } else {
            None
        };
        let bytes = written.map_or(bytes, String::into_bytes);
        let address = format!(
            "data:{};base64,{}",
            kind.replace("; ", ";"),
            STANDARD.encode(bytes)
        );
        self.size += address.len();
        Some(address)
    }

    /// The pictures a `srcset` lets the browser choose from.
    fn choices(&mut self, from: &str, set: &str) -> String {
        let mut choices = Vec::new();
        let mut rest = set.trim_start_matches([' ', ',', '\n', '\t', '\r']);
        while !rest.is_empty() {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (address, after) = rest.split_at(end);
            // An address that ends with a comma has no size after it.
            let (address, size, after) = match address.strip_suffix(',') {
                Some(address) => (address, "", after),
                None => {
                    let (size, after) = after.split_once(',').unwrap_or((after, ""));
                    (address, size.trim(), after)
                }
            };
            let address = self
                .address(from, address)
                .unwrap_or_else(|| address.to_owned());
            choices.push(format!("{address} {size}").trim_end().to_owned());
            rest = after.trim_start_matches([' ', ',', '\n', '\t', '\r']);
        }
        choices.join(", ")
    }

    /// A stylesheet with the files it names in it.
    fn style(&mut self, from: &str, css: &str) -> String {
        let mut out = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(at) = rest.find(['/', '"', '\'', 'u', 'U', '@']) {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let quoted = |text: &str| {
                let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
                Some(text[1..].find(quote)? + 2)
            };
            let start = |word: &str| {
                rest.get(..word.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(word))
            };
            let end = if rest.starts_with("/*") {
                rest.find("*/").map_or(rest.len(), |end| end + 2)
            } else if let Some(end) = quoted(rest) {
                end
            } else if start("@import") {
                let gap = rest[7..].len() - rest[7..].trim_start().len() + 7;
                match quoted(&rest[gap..]) {
                    Some(end) => {
                        let name = &rest[gap + 1..gap + end - 1];
                        let address = self.address(from, name);
                        let address = address.unwrap_or_else(|| name.to_owned());
                        out.push_str(&format!("@import url(\"{address}\")"));
                        rest = &rest[gap + end..];
                        continue;
                    }
                    None => 7,
                }
            } else if start("url(") {
                match rest.find(')') {
                    Some(end) => {
                        let name = rest[4..end].trim().trim_matches(['"', '\'']);
                        match self.address(from, name) {
                            Some(address) => out.push_str(&format!("url(\"{address}\")")),
                            None => out.push_str(&rest[..=end]),
                        }
                        rest = &rest[end + 1..];
                        continue;
                    }
                    None => rest.len(),
                }
            } else {
                1
            };
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        }
        out.push_str(rest);
        out
    }

    /// A script that imports others by names the page knows. Other files it names are kept for it
    /// to ask for.
    fn script(&mut self, from: &str, js: &str) -> String {
        let mut out = String::with_capacity(js.len());
        let mut at = 0;
        for name in quoted_names(js) {
            let before = js[..name.start - 1].trim_end();
            let before = before.strip_suffix('(').map_or(before, str::trim_end);
            let imports = ["import", "from"].iter().any(|word| before.ends_with(word));
            let text = &js[name.clone()];
            if imports {
                let near = ["./", "../", "/"]
                    .iter()
                    .any(|start| text.starts_with(start));
                let Some(path) = resolve(from, text).filter(|_| near) else {
                    continue;
                };
                if self.module(&path) {
                    out.push_str(&js[at..name.start]);
                    out.push_str(MODULE);
                    out.push_str(&relative(self.page, &path));
                    at = name.end;
                }
            } else if let Some(path) = resolve(self.page, text)
                && path != self.page
                && !self.named.contains(&path)
                && self.file(&path).is_some()
            {
                self.named.insert(path);
            }
        }
        out.push_str(&js[at..]);
        out
    }

    /// Whether the script at `path` can be imported, which it can from now on.
    fn module(&mut self, path: &str) -> bool {
        if !self.modules.contains_key(path) {
            // Scripts may import each other in a circle.
            self.modules.insert(path.to_owned(), None);
            let address = self.data(path);
            self.modules.insert(path.to_owned(), address);
            return self.modules[path].is_some();
        }
        true
    }

    /// The page's import map, with where the scripts in it are.
    fn import_map(&mut self, own: Value) -> Value {
        let mut map = match own {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        let page = self.page.to_owned();
        let mut imports = match map.remove("imports") {
            Some(Value::Object(imports)) => imports,
            _ => Map::new(),
        };
        for address in imports.values_mut() {
            if let Some(path) = address.as_str().and_then(|to| resolve(&page, to))
                && let Some(data) = self.data(&path)
            {
                *address = data.into();
            }
        }
        for (path, address) in &self.modules {
            if let Some(address) = address {
                let name = format!("{MODULE}{}", relative(&page, path));
                imports.insert(name, address.clone().into());
            }
        }
        map.insert("imports".to_owned(), Value::Object(imports));
        Value::Object(map)
    }
}

/// Where what comes first in a page goes: into its head, or after its doctype.
fn start_of(text: &str) -> Range<usize> {
    let doc = tokenize(text, false);
    let after = |tag: &str| {
        let element = doc.elements.iter().find(|element| element.tag == tag)?;
        Some(element.span.open_end)
    };
    let doctype = || {
        let start = text.len()
            - text
                .trim_start_matches(['\u{feff}', ' ', '\n', '\r', '\t'])
                .len();
        let is_doctype = text[start..]
            .get(..9)
            .is_some_and(|start| start.eq_ignore_ascii_case("<!doctype"));
        let end = is_doctype.then(|| text[start..].find('>')).flatten()?;
        Some(start + end + 1)
    };
    let at = after("head")
        .or_else(|| after("html"))
        .or_else(doctype)
        .unwrap_or(0);
    at..at
}

/// JSON as a script or an import map holds it.
fn in_script(value: &Value) -> String {
    value.to_string().replace('<', "\\u003c")
}

/// The strings of a script that may name a file: short, on one line and with an extension.
fn quoted_names(js: &str) -> Vec<Range<usize>> {
    let bytes = js.as_bytes();
    let mut names = Vec::new();
    let mut from = 0;
    while let Some(at) = bytes[from..]
        .iter()
        .position(|b| matches!(b, b'"' | b'\'' | b'`'))
    {
        let start = from + at + 1;
        let quote = bytes[start - 1];
        // A quote in a comment or in a pattern may open nothing, so the next is looked at too.
        from = start;
        let rest = &bytes[start..bytes.len().min(start + LONGEST_NAME)];
        let end = rest
            .iter()
            .position(|b| *b == quote || matches!(b, b'\n' | b'<' | b'\\'));
        let Some(end) = end.filter(|end| rest[*end] == quote) else {
            continue;
        };
        let name = js[start..start + end]
            .split(['?', '#'])
            .next()
            .unwrap_or("");
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);
        if extension.is_some_and(|e| {
            (1..=8).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric())
        }) {
            names.push(start..start + end);
        }
    }
    names
}

/// The path of the file at `to` as the page at `from` names it.
fn relative(from: &str, to: &str) -> String {
    let folders: Vec<&str> = from.split('/').collect();
    let parts: Vec<&str> = to.split('/').collect();
    let (folders, last) = (&folders[..folders.len() - 1], parts.len() - 1);
    let shared = folders
        .iter()
        .zip(&parts[..last])
        .take_while(|(a, b)| a == b)
        .count();
    let up = "../".repeat(folders.len() - shared);
    format!("{up}{}", parts[shared..].join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &[(&str, &str, &str)] = &[
        (
            "shared/base.css",
            "text/css; charset=utf-8",
            "@import 'deep/colors.css' screen;/* url(no.png) */\nb{background:URL( \"a.png\" )}",
        ),
        (
            "shared/deep/colors.css",
            "text/css; charset=utf-8",
            "@import '../base.css';i{}",
        ),
        ("shared/a.png", "image/png", "A"),
        ("site/img/ảnh 1.png", "image/png", "B"),
        ("site/data.csv", "text/csv; charset=utf-8", "a,b"),
        (
            "site/app.js",
            "text/javascript; charset=utf-8",
            "import {x} from './lib/x.js';fetch('data.csv')",
        ),
        (
            "site/lib/x.js",
            "text/javascript; charset=utf-8",
            "import \"../app.js\";export * from '/shared/y.js'",
        ),
        (
            "shared/y.js",
            "text/javascript; charset=utf-8",
            "export const y = 1",
        ),
    ];

    fn made(text: &str, asked: &[&str]) -> Alone {
        let read = |path: &str| {
            let (_, kind, text) = FILES.iter().find(|(name, ..)| *name == path)?;
            Some((text.as_bytes().to_vec(), *kind))
        };
        let kept = [("tasks".to_owned(), "</script>".to_owned())].into();
        let asked: Vec<String> = asked.iter().map(|file| (*file).to_owned()).collect();
        alone("site/plan.html", text, &kept, &asked, &read).unwrap()
    }

    /// The text of each file put into `text`, those within others too.
    fn within(text: &str) -> Vec<String> {
        text.split(";base64,")
            .skip(1)
            .flat_map(|data| {
                let end = data.find(|c: char| !c.is_ascii_alphanumeric() && !"+/=".contains(c));
                let data = STANDARD.decode(&data[..end.unwrap_or(data.len())]).unwrap();
                let data = String::from_utf8(data).unwrap();
                let mut all = within(&data);
                all.push(data);
                all
            })
            .collect()
    }

    // Failure cases: a page that was sent to someone loses its styles, pictures or data, or what
    // is around the changes is written anew.
    #[test]
    fn a_page_holds_what_its_markup_and_styles_load() {
        let page = "<!doctype html>\n<head><title>T</title>\
            <link rel=stylesheet href=../shared/base.css?v=1><link rel=preload href=x.css></head>\
            <body><IMG Src='img/%E1%BA%A3nh%201.png' alt=\"a > b\" srcset=\"img/ảnh%201.png 2x, no.png\">\
            <p style=\"background:url(&quot;/shared/a.png&quot;)\">img src=\"/shared/a.png\"</p>\
            <a href=\"other.html\">o</a><img src=\"https://a.b/c.png\"><img src=no.png></body>";
        let alone = made(page, &[]);
        assert_eq!(alone.missing, ["no.png"]);
        let files = within(&alone.text);
        assert_eq!(files.iter().filter(|file| *file == "B").count(), 2);
        assert_eq!(files.iter().filter(|file| *file == "A").count(), 2);
        let style = files
            .iter()
            .find(|file| file.contains("/* url(no.png) */"))
            .unwrap();
        assert!(
            style.starts_with("@import url(\"data:text/css;charset=utf-8;base64,"),
            "{style}"
        );
        assert!(style.contains("\") screen;/* url(no.png) */\nb{background:url(\"data:image/png;"));
        for kept in [
            "<!doctype html>\n<head><meta charset=\"utf-8\">",
            "alt=\"a > b\"",
            "<link rel=preload href=x.css>",
            ">img src=\"/shared/a.png\"</p><a href=\"other.html\">o</a><img src=\"https://a.b/c.png\">\
             <img src=no.png></body>",
            ", no.png\"",
        ] {
            assert!(alone.text.contains(kept), "{kept}\n{}", alone.text);
        }
    }

    // Failure cases: a script that came in several files does not start, or it asks for data that
    // is not in the file.
    #[test]
    fn a_page_holds_what_its_scripts_load() {
        let page = "<script type=module src=app.js></script><script>let s = \"it's\", \
            f = 'img/ảnh 1.png', g = 'site.none', h = 'plan.html'</script>";
        let alone = made(page, &["site/app.js", "shared/a.png"]);
        let (given, rest) = alone
            .text
            .split_once("} = {")
            .unwrap()
            .1
            .split_once("};\n")
            .unwrap();
        let given: Value = serde_json::from_str(&format!("{{{given}}}")).unwrap();
        let files: Vec<_> = given["files"].as_object().unwrap().keys().collect();
        assert_eq!(files, ["../shared/a.png", "data.csv", "img/ảnh 1.png"]);
        assert_eq!(
            (&given["root"], &given["kept"]["tasks"]),
            (&json!("../"), &json!("</script>"))
        );
        let map = rest.split_once("<script type=\"importmap\">").unwrap().1;
        let map: Value = serde_json::from_str(map.split_once("</script>").unwrap().0).unwrap();
        let names: Vec<_> = map["imports"].as_object().unwrap().keys().collect();
        assert_eq!(
            names,
            [
                "rush-file/../shared/y.js",
                "rush-file/app.js",
                "rush-file/lib/x.js"
            ]
        );
        let scripts = within(&alone.text);
        for script in [
            "import {x} from 'rush-file/lib/x.js';fetch('data.csv')",
            "import \"rush-file/app.js\";export * from 'rush-file/../shared/y.js'",
        ] {
            assert!(
                scripts.iter().any(|one| one == script),
                "{script}\n{scripts:?}"
            );
        }
        assert!(alone.missing.is_empty());

        let own = made(
            "<script type=importmap>{\"imports\":{\"y\":\"../shared/y.js\"}}</script>\
             <script type=module>import './lib/x.js'</script>",
            &[],
        );
        assert_eq!(own.text.matches("importmap").count(), 1);
        assert!(
            own.text
                .contains("{\"imports\":{\"y\":\"data:text/javascript;charset=utf-8;base64,")
        );
        assert!(own.text.contains("\"rush-file/lib/x.js\":\"data:"));
    }

    #[test]
    fn relative_path_and_head_insertion_point_handle_nested_paths_and_markup() {
        assert_eq!(relative("a/b/c.html", "a/x/y.png"), "../x/y.png");
        assert_eq!(relative("c.html", "x/y.png"), "x/y.png");
        assert_eq!(relative("a/b/c.html", "a/b/y.png"), "y.png");
        for (page, at) in [
            ("<html lang=a><body>", 13),
            ("\n<!DOCTYPE html><p>", 16),
            ("<!-- <head> --><p>", 0),
            ("", 0),
        ] {
            assert_eq!(start_of(page), at..at, "{page}");
        }
    }
}
