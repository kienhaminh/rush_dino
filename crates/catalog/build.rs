//! Validate checked-in prompts, YAML tool definitions and the screen guide at build time.
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    name: String,
    description: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
    #[serde(default)]
    choices: BTreeMap<String, BTreeMap<String, String>>,
    discovery: Option<Discovery>,
    #[serde(default)]
    contexts: BTreeMap<String, ContextWording>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextWording {
    description: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
    #[serde(default)]
    actions: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Discovery {
    summary: String,
    aliases: Vec<String>,
    keywords: String,
    examples: Vec<String>,
}

/// One desktop screen in `guide/screens.yaml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuideScreen {
    id: String,
    name: String,
    #[serde(rename = "where")]
    location: String,
    summary: String,
    docs: Vec<String>,
    tools: Vec<String>,
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    compile_prompts(&out);
    compile_tool_catalog(&out);
    compile_guide(&out);
    compile_skills(&out);
    compile_plugins(&out);
}

fn compile_prompts(out: &Path) {
    let root = PathBuf::from("prompts");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut prompts = BTreeMap::new();
    for folder in ["", "chat", "jobs", "recovery", "media"] {
        let dir = root.join(folder);
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "md") || path.ends_with("README.md") {
                continue;
            }
            let stem = path.file_stem().unwrap().to_str().unwrap();
            // Standalone documents are embedded whole by their callers.
            if matches!(
                stem,
                "system" | "providers" | "compaction" | "heartbeat" | "page-answer"
            ) {
                continue;
            }
            let topic = stem.replace('-', "_");
            let text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            let sections = text
                .strip_prefix("# ")
                .unwrap_or_else(|| panic!("{} must start with a heading", path.display()));
            for section in sections.split("\n# ") {
                let (title, body) = section.split_once('\n').expect("missing prompt body");
                let key = title.to_ascii_lowercase().replace(' ', "_");
                let id = format!("{topic}.{key}");
                assert!(
                    !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                    "invalid prompt heading: {id}"
                );
                assert!(!body.trim().is_empty(), "empty prompt: {id}");
                assert!(
                    prompts.insert(id.clone(), body.trim().to_owned()).is_none(),
                    "duplicate prompt: {id}"
                );
            }
        }
    }
    let mut code = String::from(
        "/// Embed a prompt by file and section heading.\n#[macro_export]\nmacro_rules! prompt {\n",
    );
    for (id, body) in prompts {
        writeln!(code, "    ({id}) => {{ {body:?} }};").unwrap();
    }
    code.push_str("}\n");
    fs::write(out.join("prompts.rs"), code).unwrap();
}

fn compile_tool_catalog(out: &Path) {
    let root = PathBuf::from("tools");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut code = String::new();
    let mut lookup = String::new();
    let mut paths: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    for path in paths {
        if path.extension().is_none_or(|ext| ext != "yaml") {
            continue;
        }
        let yaml = fs::read_to_string(&path).unwrap();
        let Declaration {
            name,
            description,
            fields,
            choices,
            discovery,
            contexts,
        } = serde_yaml::from_str(&yaml).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let id = path.file_stem().unwrap().to_str().unwrap();
        assert!(
            id.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "invalid tool id {id}"
        );
        assert!(!description.trim().is_empty(), "empty description in {id}");
        let key = id.to_ascii_uppercase();
        assert_eq!(name, id, "tool name must match its filename");
        for (context, wording) in contexts {
            assert!(
                !context.is_empty() && context.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "invalid context {id}.{context}"
            );
            assert!(
                !wording.description.trim().is_empty(),
                "empty description in {id}.{context}"
            );
            for (field, text) in &wording.fields {
                assert!(
                    fields.contains_key(field) && !text.trim().is_empty(),
                    "invalid field override {id}.{context}.{field}"
                );
            }
            for (action, text) in &wording.actions {
                assert!(
                    choices
                        .get("action")
                        .is_some_and(|labels| labels.contains_key(action))
                        && !text.trim().is_empty(),
                    "invalid action override {id}.{context}.{action}"
                );
            }
            let symbol = format!("{key}_{}", context.to_ascii_uppercase());
            let description = wording.description;
            let fields: Vec<_> = wording.fields.iter().collect();
            let actions: Vec<_> = wording.actions.iter().collect();
            writeln!(code, "pub const {symbol}: ContextWording = ContextWording {{ description: {description:?}, fields: &{fields:?}, actions: &{actions:?} }};").unwrap();
        }
        let fields: Vec<_> = fields.iter().collect();
        let choices: Vec<_> = choices
            .iter()
            .map(|(path, labels)| {
                let labels: Vec<_> = labels.iter().collect();
                format!("({path:?}, &{labels:?})")
            })
            .collect();
        writeln!(code,
                    "pub static {key}: ToolSpec = ToolSpec::new({name:?}, {description:?}, &{fields:?}, &[{}]);",
                    choices.join(",")
                ).unwrap();
        if let Some(Discovery {
            summary,
            aliases,
            keywords,
            examples,
        }) = discovery
        {
            writeln!(lookup, "{name:?} => Some(Discovery {{summary: {summary:?}, aliases: &{aliases:?}, keywords: {keywords:?}, examples: &{examples:?}}}),").unwrap();
        }
    }
    writeln!(
        code,
        "pub fn lookup(name: &str) -> Option<Discovery> {{
        match name {{ {lookup} _ => None }}
    }}"
    )
    .unwrap();
    fs::write(out.join("tool_catalog.rs"), code).unwrap();
}

/// Embeds each screen of `guide/screens.yaml` with the user-doc pages or sections it names
/// (`page.md` or `page.md#heading-slug` under `landing/content/docs`), so a renamed heading, a
/// missing page or an unknown tool fails the build.
fn compile_guide(out: &Path) {
    let path = PathBuf::from("guide/screens.yaml");
    let docs = PathBuf::from("../../landing/content/docs");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rerun-if-changed={}", docs.display());
    let yaml = fs::read_to_string(&path).unwrap();
    let screens: Vec<GuideScreen> =
        serde_yaml::from_str(&yaml).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut ids = BTreeSet::new();
    let mut code = String::from("pub static SCREENS: &[Screen] = &[\n");
    for screen in screens {
        let id = &screen.id;
        assert!(
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "invalid guide screen id {id:?}"
        );
        assert!(ids.insert(id.clone()), "duplicate guide screen {id}");
        assert!(
            ![&screen.name, &screen.location, &screen.summary]
                .iter()
                .any(|field| field.trim().is_empty())
                && !screen.docs.is_empty(),
            "guide screen {id} needs a name, where, summary and docs"
        );
        for tool in &screen.tools {
            assert!(
                Path::new("tools").join(format!("{tool}.yaml")).is_file(),
                "guide screen {id} names unknown tool {tool}"
            );
        }
        let mut parts = String::new();
        for source in &screen.docs {
            let (page, heading) = match source.split_once('#') {
                Some((page, heading)) => (page, Some(heading)),
                None => (source.as_str(), None),
            };
            let text = fs::read_to_string(docs.join(page))
                .unwrap_or_else(|e| panic!("guide screen {id}: {page}: {e}"))
                .replace("\r\n", "\n");
            let text = doc_part(&text, heading)
                .unwrap_or_else(|| panic!("guide screen {id}: no heading {source}"));
            write!(parts, "DocPart {{ source: {source:?}, text: {text:?} }},").unwrap();
        }
        writeln!(
            code,
            "    Screen {{ id: {id:?}, name: {:?}, location: {:?}, summary: {:?}, tools: &{:?}, docs: &[{parts}] }},",
            screen.name.trim(),
            screen.location.trim(),
            screen.summary.trim(),
            screen.tools,
        )
        .unwrap();
    }
    code.push_str("];\n");
    fs::write(out.join("guide.rs"), code).unwrap();
}

/// A doc page without its front matter, headed by its title; or, with `heading`, the section
/// under the heading whose slug matches, up to the next heading of the same or a higher level.
fn doc_part(text: &str, heading: Option<&str>) -> Option<String> {
    let (title, body) = match text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
    {
        Some((front, body)) => (
            front
                .lines()
                .find_map(|line| line.strip_prefix("title:"))
                .map(|title| title.trim().trim_matches('"').to_owned()),
            body,
        ),
        None => (None, text),
    };
    let Some(heading) = heading else {
        let body = body.trim();
        return Some(match title {
            Some(title) => format!("# {title}\n\n{body}"),
            None => body.to_owned(),
        });
    };
    let mut section: Option<(usize, Vec<&str>)> = None;
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let level = line.bytes().take_while(|&b| b == b'#').count();
        let is_heading = !fenced && level > 0 && line[level..].starts_with(' ');
        match &mut section {
            Some((open, lines)) => {
                if is_heading && level <= *open {
                    break;
                }
                lines.push(line);
            }
            None if is_heading && slug(&line[level..]) == heading => {
                section = Some((level, vec![line]));
            }
            None => {}
        }
    }
    section.map(|(_, lines)| lines.join("\n").trim().to_owned())
}

/// `3. Connect a model` -> `3-connect-a-model`, `Handoffs & cards` -> `handoffs-cards`.
fn slug(heading: &str) -> String {
    let mut slug = String::new();
    for c in heading.trim().chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if (c.is_whitespace() || c == '-') && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_owned()
}

fn compile_skills(out: &Path) {
    #[derive(Deserialize)]
    struct Manifest {
        files: Vec<SkillFile>,
    }

    #[derive(Deserialize)]
    struct SkillFile {
        path: String,
    }

    let path = "skills/manifest.json";
    println!("cargo:rerun-if-changed={path}");
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let manifest: Manifest = serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{path}: {e}"));
    let paths: Vec<_> = manifest.files.into_iter().map(|file| file.path).collect();
    fs::write(out.join("skill_paths.rs"), format!("&{paths:?}")).unwrap();
}

#[path = "src/plugin_manifest.rs"]
mod plugin_manifest;

fn compile_plugins(out: &Path) {
    let root = PathBuf::from("plugins");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();

    let mut code = String::from("pub static PLUGINS: &[CatalogPlugin] = &[\n");
    let mut seen_ids = BTreeSet::new();

    for dir in dirs {
        let dir_name = dir.file_name().unwrap().to_str().unwrap();
        let manifest_path = dir.join("plugin.json");
        let manifest_raw = fs::read_to_string(&manifest_path)
            .unwrap_or_else(|e| panic!("{}: {e}", manifest_path.display()));
        let manifest: plugin_manifest::PluginManifest = serde_json::from_str(&manifest_raw)
            .unwrap_or_else(|e| panic!("{}: {e}", manifest_path.display()));
        assert_eq!(
            manifest.id, dir_name,
            "plugin id {:?} must match folder {:?}",
            manifest.id, dir_name
        );
        assert!(
            !manifest.id.is_empty()
                && manifest
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "invalid plugin id {:?}",
            manifest.id
        );
        assert!(seen_ids.insert(manifest.id.clone()), "duplicate plugin id");
        for skill in &manifest.skills {
            let skill_md = dir.join("skills").join(skill).join("SKILL.md");
            assert!(
                skill_md.is_file(),
                "plugin {} lists missing skill {}",
                manifest.id,
                skill_md.display()
            );
        }

        let mut files = Vec::new();
        collect_plugin_files(&dir, &dir, &mut files);
        files.sort();

        writeln!(
            code,
            "    CatalogPlugin {{\n        id: {:?},\n        name: {:?},\n        version: {:?},\n        description: {:?},\n        category: {:?},\n        skills: &{:?},\n        manifest_json: {:?},\n        files: &[",
            manifest.id,
            manifest.name,
            manifest.version,
            manifest.description,
            manifest.category,
            manifest.skills,
            manifest_raw,
        )
        .unwrap();
        for rel in files {
            let full = dir.join(&rel).canonicalize().unwrap();
            writeln!(
                code,
                "            CatalogPluginFile {{ path: {:?}, contents: include_bytes!({:?}) }},",
                rel,
                full.to_string_lossy(),
            )
            .unwrap();
        }
        code.push_str("        ],\n    },\n");
    }

    code.push_str("];\n");
    fs::write(out.join("plugins.rs"), code).unwrap();
}

fn collect_plugin_files(root: &Path, current: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(current).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_plugin_files(root, &path, out);
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
}
