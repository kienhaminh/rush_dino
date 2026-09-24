pub const AGENTS_MD: &str = include_str!("../templates/AGENTS.md");
pub const BOOT_MD: &str = include_str!("../templates/BOOT.md");
pub const BOOTSTRAP_MD: &str = include_str!("../templates/BOOTSTRAP.md");
pub const HEARTBEAT_MD: &str = include_str!("../templates/HEARTBEAT.md");
pub const IDENTITY_MD: &str = include_str!("../templates/IDENTITY.md");
pub const SOUL_MD: &str = include_str!("../templates/SOUL.md");
pub const TOOLS_MD: &str = include_str!("../templates/TOOLS.md");
pub const USER_MD: &str = include_str!("../templates/USER.md");
pub const CONFIG_TOML: &str = include_str!("../templates/config.toml");
pub const CREDENTIALS_TOML: &str = include_str!("../templates/credentials.toml");

/// Returns the template content, stripping YAML frontmatter if present.
pub fn get_template(content: &'static str) -> &'static str {
    strip_frontmatter(content)
}

fn strip_frontmatter(content: &'static str) -> &'static str {
    let Some(stripped) = content.strip_prefix("---") else {
        return content;
    };

    if let Some(end) = stripped.find("---") {
        let offset = end + 3;
        if offset <= stripped.len() {
            return stripped[offset..].trim_start();
        }
    }

    content
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_frontmatter() {
        let content = "---\ntitle: test\n---\nHello world";
        assert_eq!(strip_frontmatter(content), "Hello world");

        let no_frontmatter = "Hello world";
        assert_eq!(strip_frontmatter(no_frontmatter), "Hello world");
    }
}
