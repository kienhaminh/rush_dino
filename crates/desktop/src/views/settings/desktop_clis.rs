//! Which coding agent CLIs this computer has: found on disk, never run. Approved client tasks
//! (`client::computer`) use it to report this machine's capabilities and to find Codex.

/// Executable presence on this computer; never runs a CLI or inspects its sign-in state.
pub(crate) struct DesktopCli {
    pub(crate) name: &'static str,
    pub(crate) path: Option<std::path::PathBuf>,
}

pub(crate) fn detect_desktop_clis() -> Vec<DesktopCli> {
    let mut dirs: Vec<_> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        dirs.extend(
            [
                ".local/bin",
                ".opencode/bin",
                ".gemini/bin",
                ".gemini/antigravity-cli/bin",
                ".npm-global/bin",
                ".bun/bin",
                ".volta/bin",
                ".cargo/bin",
            ]
            .into_iter()
            .map(|dir| home.join(dir)),
        );
        if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            let mut node_dirs: Vec<_> = entries
                .flatten()
                .map(|entry| entry.path().join("bin"))
                .collect();
            node_dirs.sort();
            node_dirs.reverse();
            dirs.extend(node_dirs);
        }
    }
    if !cfg!(windows) {
        dirs.extend(
            ["/opt/homebrew/bin", "/usr/local/bin"]
                .into_iter()
                .map(std::path::PathBuf::from),
        );
    }
    detect_desktop_clis_in(&dirs)
}

fn detect_desktop_clis_in(dirs: &[std::path::PathBuf]) -> Vec<DesktopCli> {
    ["codex", "claude", "agy", "opencode"]
        .into_iter()
        .map(|name| {
            let path = dirs
                .iter()
                .flat_map(|dir| {
                    let mut candidates = vec![dir.join(name)];
                    if cfg!(windows) {
                        candidates.extend(
                            ["exe", "cmd", "bat"]
                                .into_iter()
                                .map(|ext| dir.join(format!("{name}.{ext}"))),
                        );
                    }
                    candidates
                })
                .find(|path| {
                    let Ok(metadata) = std::fs::metadata(path) else {
                        return false;
                    };
                    if !metadata.is_file() {
                        return false;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        metadata.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    {
                        true
                    }
                });
            DesktopCli { name, path }
        })
        .collect()
}

#[cfg(all(test, unix))]
mod desktop_cli_tests {
    use super::detect_desktop_clis_in;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn detects_executable_files_without_running_them() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("codex");
        let marker = dir.path().join("executed");
        std::fs::write(&codex, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let claude = dir.path().join("claude");
        std::fs::write(&claude, "not executable").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o644)).unwrap();

        let clis = detect_desktop_clis_in(&[dir.path().to_path_buf()]);
        assert_eq!(clis[0].path.as_deref(), Some(codex.as_path()));
        assert!(clis[1..].iter().all(|cli| cli.path.is_none()));
        assert!(!marker.exists());
    }
}
