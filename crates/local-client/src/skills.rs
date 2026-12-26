//! Read-only discovery and loading of skills installed under `<rushdino_home>/skills`.

use std::{fs, io::Read, path::PathBuf};

use rushdino_client_rpc::RemoteSkillSummary;

use crate::policy::LocalPolicy;

const MAX_SKILL_FILE_BYTES: u64 = 128 * 1024;
const MAX_ADVERTISED_SKILLS: usize = 256;
const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_COMPATIBILITY_CHARS: usize = 500;
const ALLOWED_FRONTMATTER_KEYS: &[&str] = &[
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
    "allowed-tools",
];

fn skills_dir(policy: &LocalPolicy) -> Option<PathBuf> {
    policy.rushdino_home.as_ref().map(|h| h.join("skills"))
}

/// Validates a skill directory name using the Agent Skills naming rules.
pub fn validate_skill_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if valid {
        Ok(())
    } else {
        Err(format!("invalid skill name `{name}`"))
    }
}

/// Lists valid skills installed in the local device's RushDino skills directory.
pub fn list_skills(policy: &LocalPolicy) -> Vec<RemoteSkillSummary> {
    let Some(dir) = skills_dir(policy) else {
        return Vec::new();
    };
    let Ok(root) = dir.canonicalize() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() && !file_type.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if validate_skill_name(&name).is_ok() {
            names.push(name);
        }
    }
    names.sort();

    let mut skills = Vec::new();
    for name in names {
        if skills.len() >= MAX_ADVERTISED_SKILLS {
            break;
        }
        let Ok((content, _)) = read_skill_at(&root, &name) else {
            continue;
        };
        let Some((fm_name, description)) = parse_frontmatter_summary(&content) else {
            continue;
        };
        if fm_name != name || description.is_empty() {
            continue;
        }
        skills.push(RemoteSkillSummary {
            name: fm_name,
            description,
        });
    }
    skills
}

/// Reads the raw `SKILL.md` contents and canonical path for one local skill.
pub fn read_skill(policy: &LocalPolicy, name: &str) -> Result<(String, String), String> {
    validate_skill_name(name)?;
    let dir =
        skills_dir(policy).ok_or_else(|| "RushDino home directory is unavailable".to_owned())?;
    let root = dir
        .canonicalize()
        .map_err(|_| format!("skill {name} is not installed"))?;
    read_skill_at(&root, name)
}

fn open_regular_nofollow(path: &std::path::Path) -> Result<fs::File, std::io::Error> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts.open(path)
}

fn read_skill_at(root: &std::path::Path, name: &str) -> Result<(String, String), String> {
    let path = root
        .join(name)
        .join("SKILL.md")
        .canonicalize()
        .map_err(|_| format!("skill {name} is not installed"))?;
    if !path.starts_with(root) {
        return Err(format!(
            "skill {name} resolves outside the skills directory"
        ));
    }
    let file = open_regular_nofollow(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("skill {name} SKILL.md is not a regular file"));
    }
    if meta.len() > MAX_SKILL_FILE_BYTES {
        return Err(format!(
            "skill {name} SKILL.md exceeds the 128 KiB size limit"
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_SKILL_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_SKILL_FILE_BYTES {
        return Err(format!(
            "skill {name} SKILL.md exceeds the 128 KiB size limit"
        ));
    }
    let raw = String::from_utf8(bytes)
        .map_err(|e| format!("skill {name} SKILL.md is not valid UTF-8: {e}"))?;
    let content = raw.replace("\r\n", "\n");
    Ok((content, path.to_string_lossy().into_owned()))
}

fn parse_frontmatter_summary(content: &str) -> Option<(String, String)> {
    let content = content.replace("\r\n", "\n");
    let rest = content.strip_prefix("---\n")?;
    let close = rest.find("\n---")?;
    let frontmatter = &rest[..close];

    let mut name = None;
    let mut description = None;
    let lines: Vec<&str> = frontmatter.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed_line = line.trim();
        if line.starts_with(' ')
            || line.starts_with('\t')
            || trimmed_line.is_empty()
            || trimmed_line.starts_with('#')
        {
            i += 1;
            continue;
        }
        let (key, val) = line.split_once(':')?;
        let key = key.trim();
        if !ALLOWED_FRONTMATTER_KEYS.contains(&key) {
            return None;
        }
        let trimmed = strip_inline_comment(val.trim());
        match key {
            "name" => name = Some(unquote(trimmed)?),
            "description" => {
                if let Some((parsed, next_idx)) = parse_block_scalar(trimmed, &lines, i + 1) {
                    description = Some(parsed);
                    i = next_idx;
                    continue;
                }
                description = Some(unquote(trimmed)?);
            }
            "compatibility" => {
                let value =
                    if let Some((parsed, next_idx)) = parse_block_scalar(trimmed, &lines, i + 1) {
                        i = next_idx;
                        parsed
                    } else {
                        let v = unquote(trimmed)?;
                        i += 1;
                        v
                    };
                if value.is_empty() || value.chars().count() > MAX_COMPATIBILITY_CHARS {
                    return None;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    let name = name?;
    let description = description?.trim().to_owned();
    if validate_skill_name(&name).is_err()
        || description.is_empty()
        || description.chars().count() > MAX_DESCRIPTION_CHARS
    {
        return None;
    }
    Some((name, description))
}

fn parse_block_scalar(indicator: &str, lines: &[&str], start: usize) -> Option<(String, usize)> {
    let mut chars = indicator.chars();
    let style = chars.next()?;
    if style != '|' && style != '>' {
        return None;
    }
    // Optional chomping (`-`/`+`) and indentation digit (`1`..=`9`) in either order.
    let mut seen_chomp = false;
    let mut seen_indent = false;
    for ch in chars {
        if matches!(ch, '-' | '+') && !seen_chomp {
            seen_chomp = true;
        } else if matches!(ch, '1'..='9') && !seen_indent {
            seen_indent = true;
        } else {
            return None;
        }
    }
    let fold = style == '>';
    let mut block = Vec::new();
    let mut i = start;
    while i < lines.len() {
        let next = lines[i];
        if next.starts_with(' ') || next.starts_with('\t') {
            block.push(next.trim());
            i += 1;
        } else if next.trim().is_empty() {
            block.push("");
            i += 1;
        } else {
            break;
        }
    }
    let joined = if fold {
        block
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        block.join("\n").trim().to_owned()
    };
    Some((joined, i))
}

fn strip_inline_comment(raw: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let bytes = raw.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' if in_double => escaped = true,
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'#' if !in_single && !in_double && idx > 0 && bytes[idx - 1].is_ascii_whitespace() => {
                return raw[..idx].trim_end();
            }
            _ => {}
        }
    }
    raw
}

fn unquote(raw: &str) -> Option<String> {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next()? {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            } else {
                out.push(ch);
            }
        }
        Some(out)
    } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        Some(raw[1..raw.len() - 1].replace("''", "'"))
    } else {
        Some(raw.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_skill(root: &std::path::Path, dir: &str, content: &str) {
        let skill_dir = root.join("skills").join(dir);
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(skill_dir.join("SKILL.md"), content).unwrap();
    }

    #[test]
    fn lists_and_reads_valid_local_skills_and_blocks_escapes_and_bad_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let rd_home = home.join(".rushdino");
        fs::create_dir_all(rd_home.join("skills")).unwrap();

        write_skill(
            &rd_home,
            "alpha-skill",
            "---\nname: alpha-skill\ndescription: \"Alpha helper\"\n---\n\nDo alpha.\n",
        );
        write_skill(
            &rd_home,
            "beta-skill",
            "---\nname: beta-skill\ndescription: >-\n  Beta folded\n  summary\n---\n\nDo beta.\n",
        );
        // Mismatched frontmatter name is skipped.
        write_skill(
            &rd_home,
            "mismatch",
            "---\nname: other\ndescription: Bad\n---\n\nBody.\n",
        );
        // Oversized file is skipped and rejected on read.
        let big = format!(
            "---\nname: huge-skill\ndescription: Big\n---\n\n{}",
            "x".repeat(MAX_SKILL_FILE_BYTES as usize + 10)
        );
        write_skill(&rd_home, "huge-skill", &big);

        // Symlink escaping skills root is skipped and rejected.
        #[cfg(unix)]
        {
            let outside = tmp.path().join("outside-skill");
            fs::create_dir_all(&outside).unwrap();
            fs::write(
                outside.join("SKILL.md"),
                "---\nname: escape-skill\ndescription: Escape\n---\n\nSecret.\n",
            )
            .unwrap();
            std::os::unix::fs::symlink(&outside, rd_home.join("skills").join("escape-skill"))
                .unwrap();
        }

        let policy = LocalPolicy::with_homes(Some(home), Some(rd_home.clone()));
        let list = list_skills(&policy);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "alpha-skill");
        assert_eq!(list[0].description, "Alpha helper");
        assert_eq!(list[1].name, "beta-skill");
        assert_eq!(list[1].description, "Beta folded summary");

        let (content, path) = read_skill(&policy, "alpha-skill").unwrap();
        assert!(content.contains("Do alpha."));
        assert!(path.ends_with("alpha-skill/SKILL.md"));

        assert!(read_skill(&policy, "huge-skill").is_err());
        assert!(read_skill(&policy, "../alpha-skill").is_err());
        #[cfg(unix)]
        assert!(read_skill(&policy, "escape-skill").is_err());

        // CRLF, escaped quotes, inline comments, unknown keys, and >1024 descriptions.
        write_skill(
            &rd_home,
            "crlf-skill",
            "---\r\nname: crlf-skill # inline\r\ndescription: \"Line \\\"one\\\"\"\r\n---\r\n\r\nBody.\r\n",
        );
        write_skill(
            &rd_home,
            "unknown-key",
            "---\nname: unknown-key\ndescription: Bad\nextra: nope\n---\n\nBody.\n",
        );
        write_skill(
            &rd_home,
            "long-desc",
            &format!(
                "---\nname: long-desc\ndescription: {}\n---\n\nBody.\n",
                "a".repeat(MAX_DESCRIPTION_CHARS + 1)
            ),
        );
        let list = list_skills(&policy);
        assert_eq!(list.len(), 3);
        let crlf = list.iter().find(|s| s.name == "crlf-skill").unwrap();
        assert_eq!(crlf.description, "Line \"one\"");
        let (crlf_content, _) = read_skill(&policy, "crlf-skill").unwrap();
        assert!(!crlf_content.contains("\r\n"));
        assert!(!list.iter().any(|s| s.name == "unknown-key"));
        assert!(!list.iter().any(|s| s.name == "long-desc"));
    }
}
