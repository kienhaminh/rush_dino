//! Embed built-in plugins (`plugins/`) and built-in core skills (`skills/`) at build time,
//! enforcing manifest, directory, frontmatter, and uniqueness invariants before compilation.
use std::{
    collections::BTreeSet,
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

#[allow(dead_code, unreachable_pub)]
#[path = "src/plugin/manifest.rs"]
mod manifest;

fn main() {
    println!("cargo:rerun-if-changed=src/plugin/manifest.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let core_skills = compile_core_skills(&out);
    compile_plugins(&out, &core_skills);
}

fn compile_core_skills(out: &Path) -> BTreeSet<String> {
    let root = PathBuf::from("skills");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();

    let mut code = String::from("pub(crate) static CORE_SKILLS: &[BuiltinSkill] = &[\n");
    let mut names = BTreeSet::new();

    for dir in dirs {
        println!("cargo:rerun-if-changed={}", dir.display());
        let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(
            manifest::is_valid_id(&name),
            "invalid core skill folder name {name:?}"
        );
        validate_skill_markdown(&dir.join("SKILL.md"), &name);
        assert!(names.insert(name.clone()), "duplicate core skill {name}");

        let mut files = Vec::new();
        collect_files(&dir, &dir, &mut files);
        files.sort();

        writeln!(
            code,
            "    BuiltinSkill {{\n        name: {name:?},\n        files: &["
        )
        .unwrap();
        for rel in files {
            let full = dir.join(&rel).canonicalize().unwrap();
            println!("cargo:rerun-if-changed={}", dir.join(&rel).display());
            writeln!(
                code,
                "            BuiltinFile {{ path: {:?}, contents: include_bytes!({:?}) }},",
                rel,
                full.to_string_lossy(),
            )
            .unwrap();
        }
        code.push_str("        ],\n    },\n");
    }

    code.push_str("];\n");
    fs::write(out.join("core_skills.rs"), code).unwrap();
    names
}

fn compile_plugins(out: &Path, core_skills: &BTreeSet<String>) {
    let root = PathBuf::from("plugins");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();

    let mut code = String::from("pub(crate) static PLUGINS: &[BuiltinPlugin] = &[\n");
    let mut seen_ids = BTreeSet::new();
    let mut seen_skills = BTreeSet::new();

    for dir in dirs {
        println!("cargo:rerun-if-changed={}", dir.display());
        let dir_name = dir.file_name().unwrap().to_str().unwrap();
        let manifest_path = dir.join("plugin.json");
        let manifest_raw = fs::read_to_string(&manifest_path)
            .unwrap_or_else(|e| panic!("{}: {e}", manifest_path.display()));
        let manifest: manifest::PluginManifest = serde_json::from_str(&manifest_raw)
            .unwrap_or_else(|e| panic!("{}: {e}", manifest_path.display()));

        assert_eq!(
            manifest.id, dir_name,
            "plugin id {:?} must match folder {:?}",
            manifest.id, dir_name
        );
        assert!(
            manifest::is_valid_id(&manifest.id),
            "invalid plugin id {:?}",
            manifest.id
        );
        assert!(
            !manifest.name.trim().is_empty()
                && !manifest.version.trim().is_empty()
                && !manifest.description.trim().is_empty()
                && !manifest.category.trim().is_empty(),
            "plugin {} must declare non-empty name, version, description, and category",
            manifest.id
        );
        assert!(seen_ids.insert(manifest.id.clone()), "duplicate plugin id");

        let mut declared_skills = BTreeSet::new();
        for skill in &manifest.skills {
            assert!(
                manifest::is_valid_id(skill),
                "plugin {} has invalid skill id {skill:?}",
                manifest.id
            );
            assert!(
                declared_skills.insert(skill.clone()),
                "plugin {} lists duplicate skill {skill}",
                manifest.id
            );
            assert!(
                !core_skills.contains(skill),
                "plugin {} skill {} collides with built-in core skill",
                manifest.id,
                skill
            );
            assert!(
                seen_skills.insert(skill.clone()),
                "duplicate plugin skill {skill}"
            );
            validate_skill_markdown(&dir.join("skills").join(skill).join("SKILL.md"), skill);
        }

        // Refuse orphan skill directories not listed in `plugin.json`.
        let skills_root = dir.join("skills");
        if skills_root.is_dir() {
            println!("cargo:rerun-if-changed={}", skills_root.display());
            for entry in fs::read_dir(&skills_root).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    let folder = path.file_name().unwrap().to_str().unwrap();
                    assert!(
                        declared_skills.contains(folder),
                        "plugin {} has orphan skill folder {:?} not listed in plugin.json",
                        manifest.id,
                        folder
                    );
                }
            }
        }

        let mut files = Vec::new();
        collect_files(&dir, &dir, &mut files);
        files.sort();

        writeln!(
            code,
            "    BuiltinPlugin {{\n        id: {:?},\n        name: {:?},\n        version: {:?},\n        description: {:?},\n        category: {:?},\n        default_enabled: {:?},\n        skills: &{:?},\n        tools: &{:?},\n        views: &{:?},\n        files: &[",
            manifest.id,
            manifest.name,
            manifest.version,
            manifest.description,
            manifest.category,
            manifest.default_enabled,
            manifest.skills,
            manifest.tools,
            manifest.views,
        )
        .unwrap();
        for rel in files {
            let full = dir.join(&rel).canonicalize().unwrap();
            println!("cargo:rerun-if-changed={}", dir.join(&rel).display());
            writeln!(
                code,
                "            BuiltinFile {{ path: {:?}, contents: include_bytes!({:?}) }},",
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

fn validate_skill_markdown(path: &Path, expected_name: &str) {
    assert!(path.is_file(), "missing skill file {}", path.display());
    let raw = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()));
    let normalized = raw.replace("\r\n", "\n");
    let rest = normalized
        .strip_prefix("---\n")
        .unwrap_or_else(|| panic!("{}: missing YAML frontmatter opening '---'", path.display()));
    let (fm, _) = rest
        .split_once("\n---\n")
        .or_else(|| rest.strip_suffix("\n---").map(|f| (f, "")))
        .unwrap_or_else(|| panic!("{}: missing YAML frontmatter closing '---'", path.display()));

    let mut found_name = None;
    let mut found_desc = None;
    for line in fm.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let v = v.trim().trim_matches('"').trim_matches('\'').trim();
        match k.trim() {
            "name" if !v.is_empty() => found_name = Some(v.to_owned()),
            "description" if !v.is_empty() => found_desc = Some(v.to_owned()),
            _ => {}
        }
    }
    assert_eq!(
        found_name.as_deref(),
        Some(expected_name),
        "{}: frontmatter `name` must match folder {:?}",
        path.display(),
        expected_name
    );
    assert!(
        found_desc.is_some(),
        "{}: frontmatter `description` must be non-empty",
        path.display()
    );
}

fn collect_files(root: &Path, current: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(current).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            println!("cargo:rerun-if-changed={}", path.display());
            collect_files(root, &path, out);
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
