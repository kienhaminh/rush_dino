use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=../catalog/prompts/chat");
    // Emit literals so format! still checks template arguments at compile time.
    let mut prompts = BTreeMap::new();
    let root = PathBuf::from("../catalog/prompts/chat");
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
    let mut code = String::from("/// Embed a chat prompt by file and section heading.\n#[macro_export]\nmacro_rules! chat_prompt {\n");
    for (id, body) in prompts {
        writeln!(code, "    ({id}) => {{ {body:?} }};").unwrap();
    }
    code.push_str("}\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("chat_prompts.rs"), code).unwrap();
}
