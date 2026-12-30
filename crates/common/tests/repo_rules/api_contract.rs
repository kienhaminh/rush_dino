//! The desktop's API contract, `crates/desktop/api-contract.txt`: every server route the app
//! calls and every field of a struct it sends or reads, grouped by API level. A server reports
//! its level in `/healthz` (`API_LEVEL`) and a desktop shows a server's data only from its own
//! level up (`DESKTOP_API_LEVEL`), so a desktop never meets a server that lacks what it reads.
//!
//! What these rules keep true:
//! - everything the desktop's code uses is listed in some level, so a change that makes the app
//!   read something new has to add a level, and the level goes up with it;
//! - a published level never changes: its SHA-256 is pinned in [`LEVELS`];
//! - the server's and the desktop's constants both name the highest level.
//!
//! Structs that never travel between the app and a RushDino server (saved files, GitHub, the
//! app's own state) are listed once under `[local]` instead, outside any level, by name and the
//! file that declares them. Fields are named by struct name alone, so moving a struct to another
//! file changes nothing. Entries that are new to the code but not to the wire (a struct or Rust
//! field renamed with its JSON kept, a route written another way) go under `[renamed]`: servers
//! already serve them, so they need no level.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

pub const CONTRACT: &str = "crates/desktop/api-contract.txt";
const DESKTOP: &str = "crates/desktop";
const DESKTOP_SRC: &str = "crates/desktop/src";
const SERVER_LEVEL: (&str, &str) = ("crates/server/src/devices.rs", "API_LEVEL");
const DESKTOP_LEVEL: (&str, &str) = ("crates/desktop/src/client/backend.rs", "DESKTOP_API_LEVEL");
const LOCAL: &str = "[local]";
const RENAMED: &str = "[renamed]";
const PIN_TABLE: &str = "LEVELS in crates/common/tests/repo_rules/api_contract.rs";

/// Each published level with the SHA-256 of its entries ([`level_digest`]). Never edit a line:
/// a new level appends one.
const LEVELS: &[(u32, &str)] = &[
    (
        1,
        "c7b5b4daf22504dc50282ef53fb4853f4bddc4b5b8e5abad9ff188bac97dcae7",
    ),
    (
        2,
        "ea0af22c2c7f37a6e1b6b2458c30668405820f2e14e180268d2959cab8132811",
    ),
    (
        3,
        "a2d96c0b5759de42a4c7ae931f4c5ef813a550918900c38b4a8133a54f4dd349",
    ),
    (
        4,
        "cd73bb59e8e416fd3a685949af456e2eb8a544f7d29d2eb6b5ead3c8fe0f731f",
    ),
    (
        5,
        "37af7baf2c04391831bd0231af85a97fde33fd3831c407785620cc68c953213c",
    ),
    (
        6,
        "e841aa9efaf6dd7fadbd66e48330f2dcc08c903b20c85924aa79f6dfed404b40",
    ),
    (
        7,
        "e5f3f1fe549d3fde0c2565ad028620ce43f8d58468b5a4ee6e6116aa573c1b36",
    ),
    (
        8,
        "482856ca1b02510198331e1576f8a466e5aa9e55451aab8605e1790009c4b8bf",
    ),
    (
        9,
        "5b5c0696b4d96504756535b8167e11e799d1856e1abbbdcafb71f812e198ef21",
    ),
    (
        10,
        "8fb7e99cd798b2461843a9ce48ceedd8181d8801d3e61b5fea1aced2b953ccf0",
    ),
    (
        11,
        "f6971ce7691245b943d5978a2f120227939398e258fcb9a8f92dfe76df7c1cf6",
    ),
    (
        12,
        "e90b8b4d52d5b49fd88b985cfaa3286440243220265c4a9c5ee5e6ee04252d1c",
    ),
    (
        13,
        "438072ae31c9816a08e4263627ea7643a7361271705a15ffd74e47101e5985f3",
    ),
    (
        14,
        "10ebacf68467e0d30fc2db457b326096f3141ced6b222e73e2649acfa2fdb49f",
    ),
    (
        15,
        "afbb6f2ead4249c59edf9067fb04c8fb8a95d4c38cf60548742ceadf8b4bcbba",
    ),
    (
        16,
        "25e33fac2eaee1ffe8bb4f9d8c32a0dd5b36bd0f65766b5cf684f05efd1dbb64",
    ),
    (
        17,
        "4a18421f474cdf1436c046e5f7a4b50f38ef80b0af0f0cbaaa65b69b8e9d78b2",
    ),
    (
        18,
        "675cd5f22865ca497a2ce6532f1b46d94334d5baf32cf5aee68944cf2d0a2b69",
    ),
    (
        19,
        "9271f789517b61cec0c8cf6bab41bf29bd6d684f3fcd5683c2a9b2f8997ecccf",
    ),
    (
        20,
        "54abca25aae89bba6aa1bfdfacc722f4aa5282454a6ff566980f42f99de20ef7",
    ),
    (
        21,
        "f3c52b21999e8dc181b867929e491591fc2cf83338036b772b3a0ceee5ba2c25",
    ),
    (
        22,
        "d9b15e5756928b64fbb22f3c413782c17576f5871a44e77e7f02d5ac98865f77",
    ),
    (
        23,
        "e42811a378efb7aaff00c932b7f126a0a4ed9efd58308467ce804c119cf4406d",
    ),
    (
        24,
        "89a7c3472f6df53b201d6b6715b8e8169910c2283ee639272215eb61d65af70b",
    ),
];

/// A struct by the file that declares it (relative to `crates/desktop`) and its name.
pub type StructId = (String, String);

/// What the desktop's code uses: the routes it calls and the fields of each struct that derives
/// `Serialize` or `Deserialize`.
#[derive(Debug, Default)]
pub struct Usage {
    pub routes: BTreeSet<String>,
    pub structs: BTreeMap<StructId, BTreeSet<String>>,
}

impl Usage {
    /// `route …` and `field Struct.field` lines for everything but the `local` structs.
    fn entries(&self, local: &BTreeSet<StructId>) -> BTreeSet<String> {
        let fields = self
            .structs
            .iter()
            .filter(|(id, _)| !local.contains(*id))
            .flat_map(|((_, name), fields)| {
                fields.iter().map(move |f| format!("field {name}.{f}"))
            });
        self.routes
            .iter()
            .map(|route| format!("route {route}"))
            .chain(fields)
            .collect()
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Contract {
    /// Level number and its entries, in file order.
    pub levels: Vec<(u32, BTreeSet<String>)>,
    pub local: BTreeSet<StructId>,
    /// Entries every level already has under another name in the code.
    pub renamed: BTreeSet<String>,
}

/// The digest a level is pinned by: its entries, sorted, one per line.
pub fn level_digest(entries: &BTreeSet<String>) -> String {
    let mut hasher = Sha256::new();
    for entry in entries {
        hasher.update(entry.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

pub fn parse_contract(text: &str) -> Result<Contract, String> {
    enum Section {
        None,
        Level,
        Local,
        Renamed,
    }
    let mut contract = Contract::default();
    let mut section = Section::None;
    for (number, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = || format!("{CONTRACT}:{}", number + 1);
        if line == LOCAL {
            section = Section::Local;
        } else if line == RENAMED {
            section = Section::Renamed;
        } else if let Some(level) = line
            .strip_prefix("[level ")
            .and_then(|rest| rest.strip_suffix(']'))
        {
            let level: u32 = level
                .trim()
                .parse()
                .map_err(|_| format!("{}: `{line}` is not a level", at()))?;
            contract.levels.push((level, BTreeSet::new()));
            section = Section::Level;
        } else {
            match section {
                Section::None => return Err(format!("{}: `{line}` is outside a section", at())),
                Section::Local => {
                    let (name, file) = line
                        .strip_prefix("struct ")
                        .and_then(|rest| rest.split_once(" in "))
                        .ok_or_else(|| {
                            format!("{}: [local] lists `struct Name in src/file.rs` lines", at())
                        })?;
                    contract
                        .local
                        .insert((file.trim().to_owned(), name.trim().to_owned()));
                }
                Section::Level | Section::Renamed => {
                    if !(line.starts_with("route /") || line.starts_with("field ")) {
                        return Err(format!(
                            "{}: a level or [renamed] lists `route /api/…` and \
                             `field Struct.field` lines",
                            at()
                        ));
                    }
                    let entries = match section {
                        Section::Renamed => &mut contract.renamed,
                        _ => &mut contract.levels.last_mut().expect("a level section").1,
                    };
                    if !entries.insert(line.to_owned()) {
                        return Err(format!("{}: `{line}` is listed twice", at()));
                    }
                }
            }
        }
    }
    Ok(contract)
}

/// Every non-test `.rs` file under `dir`.
fn source_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != "tests" {
                source_files(&path, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
            out.push(path);
        }
    }
}

pub fn scan_desktop(root: &Path) -> Usage {
    let mut files = Vec::new();
    source_files(&root.join(DESKTOP_SRC), &mut files);
    let mut usage = Usage::default();
    for path in files {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let file = path
            .strip_prefix(root.join(DESKTOP))
            .unwrap_or(&path)
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        scan_source(&without_test_modules(&text), &file, &mut usage);
    }
    usage
}

/// The braces a line opens minus those it closes, outside strings, chars and `//` comments.
fn brace_delta(line: &str) -> i32 {
    let mut delta = 0;
    let mut chars = line.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '/' if chars.peek() == Some(&'/') => break,
            // A char literal such as '{' (a lifetime has no closing quote two chars on).
            '\'' => {
                let rest: String = chars.clone().take(3).collect();
                if let Some(escaped) = rest.strip_prefix('\\') {
                    if let Some(end) = escaped.find('\'') {
                        for _ in 0..end + 2 {
                            chars.next();
                        }
                    }
                } else if rest.chars().nth(1) == Some('\'') {
                    chars.next();
                    chars.next();
                }
            }
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// The text with every inline `#[cfg(test)] mod … { … }` block blanked out, so test fixtures
/// (concrete ids in routes, test-only structs) stay out of the contract.
pub fn without_test_modules(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "#[cfg(test)]" {
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim().starts_with("#[") {
                j += 1;
            }
            let item = lines.get(j).map(|l| l.trim()).unwrap_or("");
            let is_inline_mod =
                (item.starts_with("mod ") || item.starts_with("pub mod ")) && brace_delta(item) > 0;
            if is_inline_mod {
                let mut depth = brace_delta(item);
                j += 1;
                while j < lines.len() && depth > 0 {
                    depth += brace_delta(lines[j]);
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        out.push(lines[i]);
        i += 1;
    }
    out.join("\n")
}

/// `/api/…` string literals, with `{…}` placeholders as `{}` and no query.
fn scan_routes(text: &str, usage: &mut Usage) {
    let mut rest = text;
    while let Some(at) = rest.find("\"/api/") {
        let literal = &rest[at + 1..];
        let end = literal.find('"').unwrap_or(literal.len());
        let raw = &literal[..end];
        let path = raw.split('?').next().unwrap_or(raw);
        let mut route = String::new();
        let mut in_placeholder = false;
        for c in path.chars() {
            match c {
                '{' => {
                    in_placeholder = true;
                    route.push_str("{}");
                }
                '}' => in_placeholder = false,
                _ if in_placeholder => {}
                _ => route.push(c),
            }
        }
        usage.routes.insert(route);
        rest = &literal[end.min(literal.len())..];
    }
}

/// An attribute starting at `lines[i]` (`#[` …), joined, and the index after it.
fn attribute(lines: &[&str], i: usize) -> (String, usize) {
    let mut text = String::new();
    let mut depth = 0i32;
    let mut j = i;
    while j < lines.len() {
        let line = lines[j].trim();
        text.push_str(line);
        text.push(' ');
        depth += line.matches('[').count() as i32 - line.matches(']').count() as i32;
        j += 1;
        if depth <= 0 {
            break;
        }
    }
    (text, j)
}

/// The field a line inside a struct declares, if it declares one.
fn field_name(line: &str) -> Option<&str> {
    let mut rest = line.trim();
    if let Some(after) = rest.strip_prefix("pub") {
        rest = after.trim_start();
        if rest.starts_with('(') {
            let close = rest.find(')')?;
            rest = rest[close + 1..].trim_start();
        }
    }
    let rest = rest.strip_prefix("r#").unwrap_or(rest);
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let name = &rest[..end];
    let after = rest[end..].trim_start();
    let starts_ident = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    (starts_ident && after.starts_with(':') && !after.starts_with("::")).then_some(name)
}

fn is_plain_skip(attribute: &str) -> bool {
    attribute.starts_with("#[serde(")
        && attribute
            .split(|c: char| c == '(' || c == ')' || c == ',' || c.is_whitespace())
            .any(|word| word == "skip")
}

/// Named-field structs that derive `Serialize` or `Deserialize`, and their fields (a
/// `#[serde(skip)]` field never travels).
fn scan_structs(text: &str, file: &str, usage: &mut Usage) {
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if !line.starts_with("#[derive(") {
            i += 1;
            continue;
        }
        let (derive, mut j) = attribute(&lines, i);
        i = j;
        if !(derive.contains("Serialize") || derive.contains("Deserialize")) {
            continue;
        }
        // Further attributes and doc comments up to the item.
        while j < lines.len() {
            let next = lines[j].trim();
            if next.starts_with("#[") {
                j = attribute(&lines, j).1;
            } else if next.is_empty() || next.starts_with("//") {
                j += 1;
            } else {
                break;
            }
        }
        let Some(item) = lines.get(j).map(|l| l.trim()) else {
            break;
        };
        let Some(after) = item.find("struct ").map(|at| &item[at + "struct ".len()..]) else {
            continue;
        };
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let name = after[..end].to_owned();
        let tail = &after[end..];
        // A tuple or unit struct carries no field names.
        if !tail.contains('{') && (tail.contains('(') || tail.contains(';')) {
            continue;
        }
        let mut depth = brace_delta(item);
        let fields = usage.structs.entry((file.to_owned(), name)).or_default();
        let mut skip_next = false;
        let mut k = j + 1;
        while k < lines.len() && depth > 0 {
            let line = lines[k].trim();
            if depth == 1 && line.starts_with("#[") {
                let (attr, next) = attribute(&lines, k);
                skip_next |= is_plain_skip(&attr);
                k = next;
                continue;
            }
            if depth == 1 && !line.starts_with("//") {
                if let Some(field) = field_name(line) {
                    if !skip_next {
                        fields.insert(field.to_owned());
                    }
                    skip_next = false;
                }
            }
            depth += brace_delta(line);
            k += 1;
        }
        i = k;
    }
}

/// What one source file uses; `file` is its path relative to `crates/desktop`.
pub fn scan_source(text: &str, file: &str, usage: &mut Usage) {
    scan_routes(text, usage);
    scan_structs(text, file, usage);
}

/// `pub const NAME: u32 = N;` in `file`.
fn level_constant(root: &Path, (file, name): (&str, &str)) -> Result<u32, String> {
    let text = fs::read_to_string(root.join(file)).map_err(|_| format!("{file} is missing"))?;
    let needle = format!("pub const {name}: u32 = ");
    let at = text
        .find(&needle)
        .ok_or_else(|| format!("{file}: `{needle}N;` is missing"))?;
    let rest = &text[at + needle.len()..];
    rest[..rest.find(';').unwrap_or(rest.len())]
        .trim()
        .parse()
        .map_err(|_| format!("{file}: {name} is not a number"))
}

/// The contract's own consistency: consecutive levels from 1, each pinned, the constants on the
/// top level.
fn check_levels(root: &Path, contract: &Contract, pins: &[(u32, &str)], errors: &mut Vec<String>) {
    for (index, (level, entries)) in contract.levels.iter().enumerate() {
        if *level as usize != index + 1 {
            errors.push(format!(
                "{CONTRACT}: levels run 1, 2, 3…; found [level {level}] in place {}",
                index + 1
            ));
            continue;
        }
        let digest = level_digest(entries);
        match pins.iter().find(|(pinned, _)| pinned == level) {
            Some((_, pinned)) if *pinned == digest => {}
            Some(_) => errors.push(format!(
                "{CONTRACT}: [level {level}] changed; a published level never changes, so list \
                 new entries under a new level"
            )),
            None => errors.push(format!(
                "{CONTRACT}: [level {level}] is not pinned; add ({level}, \"{digest}\") to \
                 {PIN_TABLE}"
            )),
        }
    }
    if let Some((pinned, _)) = pins
        .iter()
        .find(|(pinned, _)| *pinned as usize > contract.levels.len())
    {
        errors.push(format!(
            "{CONTRACT}: [level {pinned}] is pinned in {PIN_TABLE} but missing from the file"
        ));
    }
    let top = contract.levels.len() as u32;
    for constant in [SERVER_LEVEL, DESKTOP_LEVEL] {
        match level_constant(root, constant) {
            Ok(value) if value == top => {}
            Ok(value) => errors.push(format!(
                "{}: {} is {value}, but the highest level in {CONTRACT} is {top}",
                constant.0, constant.1
            )),
            Err(error) => errors.push(error),
        }
    }
}

pub fn check_with(root: &Path, pins: &[(u32, &str)], errors: &mut Vec<String>) {
    if !root.join(DESKTOP_SRC).is_dir() {
        return;
    }
    let text = match fs::read_to_string(root.join(CONTRACT)) {
        Ok(text) => text,
        Err(_) => {
            errors.push(format!("{CONTRACT} is missing"));
            return;
        }
    };
    let contract = match parse_contract(&text) {
        Ok(contract) => contract,
        Err(error) => {
            errors.push(error);
            return;
        }
    };
    check_levels(root, &contract, pins, errors);

    let usage = scan_desktop(root);
    let listed: BTreeSet<&String> = contract
        .levels
        .iter()
        .flat_map(|(_, entries)| entries)
        .chain(&contract.renamed)
        .collect();
    let missing: BTreeSet<String> = usage
        .entries(&contract.local)
        .into_iter()
        .filter(|entry| !listed.contains(entry))
        .collect();
    if !missing.is_empty() {
        let next = contract.levels.len() + 1;
        errors.push(format!(
            "crates/desktop uses server routes or fields that {CONTRACT} does not list. A server \
             from before this change lacks them, so they start a new level: append\n\n\
             [level {next}]\n{}\n\nthen set API_LEVEL ({}) and DESKTOP_API_LEVEL ({}) to {next} \
             and pin ({next}, \"{}\") in {PIN_TABLE}. A struct that never travels between the \
             app and a RushDino server goes under [local] as `struct Name in src/file.rs` \
             instead, and an entry only renamed in the code (same JSON, same route) under \
             [renamed].",
            missing.iter().cloned().collect::<Vec<_>>().join("\n"),
            SERVER_LEVEL.0,
            DESKTOP_LEVEL.0,
            level_digest(&missing),
        ));
    }
    for (file, name) in &contract.local {
        if !usage.structs.contains_key(&(file.clone(), name.clone())) {
            errors.push(format!(
                "{CONTRACT}: [local] names struct {name} in {file}, which crates/desktop no \
                 longer declares there"
            ));
        }
    }
}

pub fn check(root: &Path, errors: &mut Vec<String>) {
    check_with(root, LEVELS, errors);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r##"
use serde::Deserialize;

/// A row the app reads.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// Its id, shaped like {"id": 1}.
    pub id: String,
    #[serde(
        default,
        alias = "old_name"
    )]
    pub(crate) name: Option<String>,
    #[serde(skip)]
    pub cache: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    r#type: Option<std::collections::HashMap<String,
        String>>,
}

#[derive(Debug, Serialize)]
struct Wrapper<T>(T);

#[derive(Debug, Clone, Copy)]
struct NotWire {
    pub x: u8,
}

#[derive(Deserialize)]
enum Kind { A { inner: u8 } }

fn calls(id: &str) {
    let _ = format!("/api/rows/{id}/notes?limit={}", 5);
    let _ = "/api/rows";
    let _ = '{';
}

#[cfg(test)]
mod tests {
    #[derive(serde::Deserialize)]
    struct Fixture { pub only_in_tests: u8 }
    fn t() { let _ = "/api/rows/abc"; }
}
"##;

    fn usage(text: &str) -> Usage {
        let mut usage = Usage::default();
        scan_source(&without_test_modules(text), "src/rows.rs", &mut usage);
        usage
    }

    #[test]
    fn the_scan_finds_wire_fields_and_routes_but_not_tests_or_skipped_fields() {
        let usage = usage(SOURCE);
        let entries: Vec<String> = usage.entries(&BTreeSet::new()).into_iter().collect();
        assert_eq!(
            entries,
            [
                "field Row.id",
                "field Row.name",
                "field Row.type",
                "route /api/rows",
                "route /api/rows/{}/notes",
            ]
        );
        let local: BTreeSet<StructId> = [("src/rows.rs".to_owned(), "Row".to_owned())].into();
        assert_eq!(usage.entries(&local).len(), 2);
    }

    fn fixture(contract: &str, server: u32, desktop: u32) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("crates/desktop/src/client")).unwrap();
        fs::create_dir_all(root.join("crates/server/src")).unwrap();
        fs::write(root.join("crates/desktop/src/rows.rs"), SOURCE).unwrap();
        fs::write(
            root.join(DESKTOP_LEVEL.0),
            format!("pub const DESKTOP_API_LEVEL: u32 = {desktop};\n"),
        )
        .unwrap();
        fs::write(
            root.join(SERVER_LEVEL.0),
            format!("pub const API_LEVEL: u32 = {server};\n"),
        )
        .unwrap();
        fs::write(root.join(CONTRACT), contract).unwrap();
        dir
    }

    const LEVEL_ONE: &str = "route /api/rows\nroute /api/rows/{}/notes\nfield Row.id\n";

    fn digest(lines: &str) -> String {
        level_digest(&lines.lines().map(str::to_owned).collect())
    }

    fn errors(dir: &tempfile::TempDir, pins: &[(u32, &str)]) -> Vec<String> {
        let mut errors = Vec::new();
        check_with(dir.path(), pins, &mut errors);
        errors
    }

    #[test]
    fn a_new_field_asks_for_a_new_level_with_its_pin() {
        let pin = digest(LEVEL_ONE);
        let dir = fixture(&format!("[level 1]\n{LEVEL_ONE}"), 1, 1);
        let errors = errors(&dir, &[(1, &pin)]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("[level 2]\nfield Row.name\nfield Row.type"));
        assert!(errors[0].contains(&digest("field Row.name\nfield Row.type")));
    }

    #[test]
    fn the_new_level_passes_once_listed_pinned_and_both_constants_move() {
        let one = digest(LEVEL_ONE);
        let two_lines = "field Row.name\nfield Row.type\n";
        let two = digest(two_lines);
        let contract = format!("[level 1]\n{LEVEL_ONE}\n[level 2]\n{two_lines}");
        assert!(errors(&fixture(&contract, 2, 2), &[(1, &one), (2, &two)]).is_empty());

        // Forgetting a constant or the pin is caught.
        let stale = errors(&fixture(&contract, 1, 2), &[(1, &one), (2, &two)]);
        assert!(stale[0].contains("API_LEVEL is 1"), "{stale:?}");
        let unpinned = errors(&fixture(&contract, 2, 2), &[(1, &one)]);
        assert!(unpinned[0].contains("is not pinned"), "{unpinned:?}");
    }

    #[test]
    fn adding_to_a_published_level_is_refused() {
        let one = digest(LEVEL_ONE);
        let contract = format!("[level 1]\n{LEVEL_ONE}field Row.name\nfield Row.type\n");
        let errors = errors(&fixture(&contract, 1, 1), &[(1, &one)]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("[level 1] changed"));
    }

    #[test]
    fn local_structs_stay_out_of_levels_and_must_exist() {
        let lines = "route /api/rows\nroute /api/rows/{}/notes\n";
        let pin = digest(lines);
        let contract = format!("[level 1]\n{lines}\n[local]\nstruct Row in src/rows.rs\n");
        assert!(errors(&fixture(&contract, 1, 1), &[(1, &pin)]).is_empty());
        // A struct of the same name elsewhere is not the local one.
        let moved = format!("[level 1]\n{lines}\n[local]\nstruct Row in src/other.rs\n");
        let moved = errors(&fixture(&moved, 1, 1), &[(1, &pin)]);
        assert!(
            moved.iter().any(|e| e.contains("field Row.id")),
            "{moved:?}"
        );
        assert!(
            moved
                .iter()
                .any(|e| e.contains("struct Row in src/other.rs")),
            "{moved:?}"
        );
    }

    #[test]
    fn a_renamed_entry_needs_no_level() {
        let pin = digest(LEVEL_ONE);
        let contract =
            format!("[level 1]\n{LEVEL_ONE}\n[renamed]\nfield Row.name\nfield Row.type\n");
        assert!(errors(&fixture(&contract, 1, 1), &[(1, &pin)]).is_empty());
    }

    #[test]
    fn the_file_format_is_strict() {
        assert!(parse_contract("route /api/x\n").is_err());
        assert!(parse_contract("[level 1]\nroute /api/x\nroute /api/x\n").is_err());
        assert!(parse_contract("[level one]\n").is_err());
        assert!(parse_contract("[local]\nfield A.b\n").is_err());
        assert!(parse_contract("[local]\nstruct A\n").is_err());
        assert!(parse_contract("[renamed]\nstruct A in src/a.rs\n").is_err());
        let parsed =
            parse_contract("# notes\n[level 1]\nroute /api/x\n\n[local]\nstruct A in src/a.rs\n")
                .unwrap();
        assert_eq!(parsed.levels.len(), 1);
        assert!(parsed
            .local
            .contains(&("src/a.rs".to_owned(), "A".to_owned())));
    }
}
