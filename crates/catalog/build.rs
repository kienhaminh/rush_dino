//! Validate checked-in prompts and YAML tool definitions at build time.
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

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    compile_prompts(&out);
    let plugin_tools = compile_plugins(&out);
    compile_tool_catalog(&out, plugin_tools);
    compile_skills(&out);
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

fn compile_tool_catalog(out: &Path, mut paths: Vec<PathBuf>) {
    let root = PathBuf::from("tools");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut code = String::new();
    let mut lookup = String::new();
    paths.extend(
        fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().path()),
    );
    let mut seen = BTreeSet::new();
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
            contexts,
        } = serde_yaml::from_str(&yaml).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let id = path.file_stem().unwrap().to_str().unwrap();
        assert!(
            id.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "invalid tool id {id}"
        );
        assert!(!description.trim().is_empty(), "empty description in {id}");
        let key = id.to_ascii_uppercase();
        assert!(seen.insert(name.clone()), "duplicate tool {name}");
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
        writeln!(lookup, "{name:?} => Some(&{key}),").unwrap();
    }
    writeln!(
        code,
        "pub fn lookup(name: &str) -> Option<&'static ToolSpec> {{
        match name {{ {lookup} _ => None }}
    }}"
    )
    .unwrap();
    fs::write(out.join("tool_catalog.rs"), code).unwrap();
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

fn compile_plugins(out: &Path) -> Vec<PathBuf> {
    let mut tools = Vec::new();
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
        for name in &manifest.tools {
            assert!(
                !name.is_empty() && name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'),
                "invalid tool {name}"
            );
            let path = dir.join("tools").join(format!("{name}.yaml"));
            assert!(path.is_file(), "missing {}", path.display());
            tools.push(path);
        }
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
            "    CatalogPlugin {{\n        id: {:?},\n        name: {:?},\n        version: {:?},\n        description: {:?},\n        category: {:?},\n        skills: &{:?},\n        tools: &{:?},\n        views: &{:?},\n        manifest_json: {:?},\n        files: &[",
            manifest.id,
            manifest.name,
            manifest.version,
            manifest.description,
            manifest.category,
            manifest.skills,
            manifest.tools,
            manifest.views,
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
    tools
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
