//! Validate the checked-in YAML at build time. No runtime directory or YAML parser is needed.
use std::{env, fmt::Write, fs, path::PathBuf};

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
    let root = PathBuf::from("../catalog/tools");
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
            writeln!(code, "pub static {key}: ToolSpec = ToolSpec {{
                name: {name:?}, description: {description:?},
                parameters: LazyLock::new(|| serde_json::from_str({:?}).expect(\"compiled tool schema\")),
            }};", encoded).unwrap();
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
        "pub(crate) fn lookup(name: &str) -> Option<Discovery> {{
        match name {{ {lookup} _ => None }}
    }}"
    )
    .unwrap();
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(output.join("tool_catalog.rs"), code).unwrap();
}
