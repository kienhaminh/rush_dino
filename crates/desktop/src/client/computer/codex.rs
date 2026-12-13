//! Read-only Codex jobs requested by an approved desktop chat.
use std::{path::PathBuf, process::Stdio};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{ApiClient, MAX_FILE_BYTES, cap_output};
use crate::client::space_mcp;

pub(super) async fn locate() -> Result<Option<PathBuf>, String> {
    tokio::task::spawn_blocking(detect)
        .await
        .map_err(|_| "Could not check for Codex".to_owned())
}

// Only check for a runnable binary. No process is started during discovery.
fn detect() -> Option<PathBuf> {
    let mut dirs: Vec<_> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        dirs.extend(
            [
                ".local/bin",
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
    detect_in(&dirs)
}

fn detect_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["codex.exe", "codex.cmd", "codex.bat"]
    } else {
        &["codex"]
    };
    dirs.iter()
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| {
            let Ok(metadata) = std::fs::metadata(path) else {
                return false;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            metadata.is_file()
        })
}

pub(super) async fn run(
    api: ApiClient,
    task: String,
    space: Option<String>,
) -> Result<String, String> {
    let executable = locate()
        .await?
        .ok_or_else(|| "Codex CLI was not found".to_owned())?;
    run_codex_with_cli(api, task, space, executable).await
}

async fn run_codex_with_cli(
    api: ApiClient,
    task: String,
    space: Option<String>,
    executable: PathBuf,
) -> Result<String, String> {
    let directory = tempfile::tempdir()
        .map_err(|_| "Could not create a temporary working directory".to_owned())?;
    let output = directory.path().join("last-message.txt");
    let mut command = tokio::process::Command::new(executable);
    command
        .current_dir(directory.path())
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SYSTEMROOT",
        "WINDIR",
        "TEMP",
        "TMP",
        "LANG",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    // The CLI always starts in the empty temporary directory. Only the bridge
    // receives the verified local root, and it is never a server filesystem path.
    let bridge = match space {
        Some(id) => Some(space_mcp::attach(api, id, &mut command).await?),
        None => None,
    };
    command
        .arg("exec")
        .arg("--sandbox")
        .arg("read-only")
        .arg("--skip-git-repo-check")
        .arg("--ephemeral")
        .arg("--ignore-user-config")
        .arg("-c")
        .arg("approval_policy=\"never\"")
        .arg("-c")
        .arg("web_search=\"disabled\"")
        .arg("--output-last-message")
        .arg(&output);
    for feature in [
        "shell_tool",
        "unified_exec",
        "view_image",
        "apps",
        "plugins",
        "hooks",
        "computer_use",
        "browser_use",
        "multi_agent",
    ] {
        command.arg("--disable").arg(feature);
    }
    command.arg("-");
    let run = execute(command, task, output);
    let Some(bridge) = bridge else {
        return run.await;
    };
    let result = tokio::select! {
        result = run => result?,
        error = bridge.wait_for_revocation() => return Err(error),
    };
    bridge.ensure_available().await?;
    Ok(result)
}

async fn execute(
    mut command: tokio::process::Command,
    task: String,
    output: PathBuf,
) -> Result<String, String> {
    let mut child = command
        .spawn()
        .map_err(|_| "Could not start Codex".to_owned())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Could not send the task to Codex".to_owned())?;
    stdin
        .write_all(task.as_bytes())
        .await
        .map_err(|_| "Could not send the task to Codex".to_owned())?;
    drop(stdin);
    let status = child
        .wait()
        .await
        .map_err(|_| "Could not wait for Codex".to_owned())?;
    if !status.success() {
        return Err("Codex did not complete successfully".to_owned());
    }
    let file = tokio::fs::File::open(output)
        .await
        .map_err(|_| "Codex did not produce a result".to_owned())?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "Could not read the Codex result".to_owned())?;
    Ok(cap_output(&String::from_utf8_lossy(&bytes)))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn discovery_only_selects_executable_codex_without_running_it() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("codex");
        let marker = dir.path().join("executed");
        let dirs = [dir.path().to_owned()];
        let other = dir.path().join("claude");
        std::fs::write(&other, "#!/bin/sh").unwrap();
        std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&codex, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        assert_eq!(detect_in(&dirs), None);
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(detect_in(&dirs), Some(codex));
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn fake_cli_receives_restricted_flags_and_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("fake-codex");
        let args_path = dir.path().join("args");
        let stdin_path = dir.path().join("stdin");
        let script = format!(
            r##"#!/bin/sh
test -z "$RUSHDINO_SPACE_MCP_TOKEN" || exit 1
printf '%s\n' "$@" > '{}'
/bin/cat > '{}'
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = '--output-last-message' ]; then shift; out="$1"; fi
  shift
done
printf 'fixture result' > "$out"
"##,
            args_path.display(),
            stdin_path.display()
        );
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let api = ApiClient::new("http://127.0.0.1:1", &"00".repeat(32)).unwrap();
        assert_eq!(
            run_codex_with_cli(api, "fixture task".into(), None, cli)
                .await
                .unwrap(),
            "fixture result"
        );
        assert_eq!(std::fs::read_to_string(stdin_path).unwrap(), "fixture task");
        let args = std::fs::read_to_string(args_path).unwrap();
        let args: Vec<_> = args.lines().collect();
        assert!(args.contains(&"--ignore-user-config"));
        assert!(args.contains(&"--ephemeral"));
        assert!(args.contains(&"web_search=\"disabled\""));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--sandbox", "read-only"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--disable", "shell_tool"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--disable", "unified_exec"])
        );
        assert_eq!(args.last(), Some(&"-"));
    }
    #[tokio::test]
    async fn codex_uses_only_a_verified_linked_folder() {
        use axum::{Json, Router, routing::post};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let app = Router::new().route(
                "/api/spaces/:id/local",
                post(|| async { Json(serde_json::json!({})) }),
            );
            axum::serve(listener, app).await.unwrap();
        });
        let api = ApiClient::new(format!("http://{addr}"), &"22".repeat(32)).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("client-test-")
            .tempdir()
            .unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let cli = dir.path().join("fake-codex");
        let marker = dir.path().join("started");
        let script = format!(
            r#"#!/bin/sh
test -n "$RUSHDINO_SPACE_MCP_TOKEN" || exit 1
/bin/pwd > '{}'
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = '--output-last-message' ]; then shift; out="$1"; fi
  shift
done
printf 'ok' > "$out"
"#,
            marker.display()
        );
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        assert!(
            run_codex_with_cli(api.clone(), "task".into(), Some(id.clone()), cli.clone())
                .await
                .is_err()
        );
        assert!(!marker.exists());
        api.link_local_space(&id, &project).await.unwrap();
        assert_eq!(
            run_codex_with_cli(api.clone(), "task".into(), Some(id.clone()), cli.clone())
                .await
                .unwrap(),
            "ok"
        );
        assert_ne!(
            std::fs::read_to_string(&marker).unwrap().trim(),
            project.canonicalize().unwrap().to_str().unwrap()
        );
        std::fs::rename(&project, dir.path().join("old-project")).unwrap();
        std::fs::create_dir(&project).unwrap();
        std::fs::remove_file(&marker).unwrap();
        assert!(
            run_codex_with_cli(api, "task".into(), Some(id), cli)
                .await
                .is_err()
        );
        assert!(!marker.exists());
        server.abort();
    }

    #[tokio::test]
    async fn relinking_the_same_folder_does_not_resume_an_approved_task() {
        use axum::{Json, Router, routing::post};
        use tokio::time::{Duration, sleep, timeout};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let app = Router::new().route(
                "/api/spaces/:id/local",
                post(|| async { Json(serde_json::json!({})) }),
            );
            axum::serve(listener, app).await.unwrap();
        });
        let api = ApiClient::new(format!("http://{addr}"), &"23".repeat(32)).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("relink-test-")
            .tempdir()
            .unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let cli = dir.path().join("fake-codex");
        let marker = dir.path().join("started");
        std::fs::write(
            &cli,
            format!(
                "#!/bin/sh\n/bin/cat > '{}'\nexec /bin/sleep 30\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        api.link_local_space(&id, &project).await.unwrap();
        let run = run_codex_with_cli(api.clone(), "review".into(), Some(id.clone()), cli);
        let relink = async {
            while !marker.is_file() {
                sleep(Duration::from_millis(20)).await;
            }
            api.unlink_local_space(&id).await.unwrap();
            api.link_local_space(&id, &project).await.unwrap();
        };
        let (result, ()) = timeout(Duration::from_secs(10), async { tokio::join!(run, relink) })
            .await
            .expect("a revoked task must stop before Codex finishes");
        assert!(result.unwrap_err().contains("no longer available"));
        assert!(api.verified_local_root(&id).await.is_ok());
        server.abort();
    }
}
