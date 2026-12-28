//! Shared by Board admission and the server's Desktop file boundary.

pub fn is_sensitive_path(path: &str) -> bool {
    path.split('/').any(|part| {
        let p = part.to_ascii_lowercase();
        part.is_empty()
            || part != part.trim()
            || part.starts_with('.')
            || part.contains(':')
            || part.chars().any(char::is_control)
            || matches!(
                p.as_str(),
                "node_modules"
                    | "vendor"
                    | "cache"
                    | "caches"
                    | "secret"
                    | "secrets"
                    | "password"
                    | "passwords"
                    | "credentials"
                    | "credentials.json"
                    | "credentials.toml"
                    | "secrets.json"
                    | "id_rsa"
                    | "id_ed25519"
                    | "target"
                    | "__pycache__"
            )
            || [
                "credentials.",
                "secrets.",
                "secret.",
                "password.",
                "passwords.",
            ]
            .iter()
            .any(|prefix| p.starts_with(prefix))
            || [".pem", ".key", ".p12", ".pfx"]
                .iter()
                .any(|suffix| p.ends_with(suffix))
    })
}

/// A Board document must be creatable as plain Markdown, including each
/// missing folder. Do not reserve a path inside a managed bundle.
pub fn valid_document(path: &str) -> bool {
    super::media::valid_path(path)
        && path.to_ascii_lowercase().ends_with(".md")
        && !is_sensitive_path(path)
        && path.split('/').all(|part| {
            let name = part.to_ascii_lowercase();
            part.len() <= 255
                && ![".canvas", ".slides", ".rdvideo"]
                    .iter()
                    .any(|ext| name.ends_with(ext))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_documents_respect_device_constraints() {
        for invalid in [
            "secret/report.md",
            "Deck.canvas/report.md",
            "Deck.SLIDES/report.md",
            "project.rdvideo/report.md",
            "report/ cache/out.md",
            "password.md",
            &format!("{}/report.md", "đ".repeat(128)),
            &format!("folder/{}.md", "a".repeat(253)),
        ] {
            assert!(!valid_document(invalid), "{invalid}");
        }
        assert!(valid_document(&format!("{}/Báo cáo.MD", "a".repeat(255))));
    }
}
