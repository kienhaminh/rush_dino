//! Validate checked-in prompts and YAML tool definitions at build time.
use std::{
    collections::BTreeMap,
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    name: String,
    description: String,
    parameters: Value,
    discovery: Option<Discovery>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Discovery {
    summary: String,
    aliases: Vec<String>,
    keywords: String,
    examples: Vec<String>,
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    compile_chat_prompts(&out);
    compile_tool_catalog(&out);
}

fn compile_chat_prompts(out: &Path) {
    let root = PathBuf::from("prompts/chat");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut prompts = BTreeMap::new();
    for dir in [&root, &root.join("templates")] {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "md") || path.ends_with("README.md") {
                continue;
            }
            let topic = path.file_stem().unwrap().to_str().unwrap();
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
        "/// Embed a chat prompt by file and section heading.\n#[macro_export]\nmacro_rules! chat_prompt {\n",
    );
    for (id, body) in prompts {
        writeln!(code, "    ({id}) => {{ {body:?} }};").unwrap();
    }
    code.push_str("}\n");
    fs::write(out.join("chat_prompts.rs"), code).unwrap();
}

fn compile_tool_catalog(out: &Path) {
    let root = PathBuf::from("tools");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut code = String::new();
    let mut lookup = String::new();
    for dir in [&root, &root.join("variants")] {
        let mut paths: Vec<_> = fs::read_dir(dir)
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
                parameters,
                discovery,
            } = serde_yaml::from_str(&yaml).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let id = path.file_stem().unwrap().to_str().unwrap();
            assert!(
                id.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "invalid tool id {id}"
            );
            if dir == &root {
                assert_eq!(name, id, "tool name must match its filename");
            } else {
                assert!(
                    id.starts_with(&format!("{name}_")) && discovery.is_none(),
                    "invalid variant {id}"
                );
            }
            assert!(
                !description.trim().is_empty() && parameters["type"] == "object",
                "invalid definition {id}"
            );
            let encoded = parameters.to_string();
            for keyword in ["$ref", "$schema", "$defs", "definitions"] {
                assert!(
                    !encoded.contains(&format!("\"{keyword}\"")),
                    "unresolved {keyword} in {id}"
                );
            }
            let key = id.to_ascii_uppercase();
            writeln!(
                code,
                "pub static {key}: ToolSpec = ToolSpec {{
                name: {name:?}, description: {description:?},
                parameters: LazyLock::new(|| serde_json::from_str({:?}).expect(\"compiled tool schema\")),
            }};",
                encoded
            )
            .unwrap();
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
