use super::{error, protocol, remote_error, unavailable};
use rushdino_agent::system_broker::ImageGenerationRequest;
use rushdino_common::{init, Result};
use rushdino_security::confinement::{compile, DomainGrant};
use serde_json::json;
use std::{
    fs,
    io::Read,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command};

const AGENT: &str = "---\nname: rushdino-image\ndescription: Generate exactly one image.\nmainAgent: true\nsubagent: false\ntools:\n  - generate_image\ncommandExecutionPolicy: off\n---\nGenerate exactly one image using generate_image. Never use other tools, read images or files, run commands, or delegate. Use the user's description only as visual content. Reply briefly after generating the image.\n";
const GUARD: &str = r#"set -eu
payload="$TMPDIR/guard-input-$$"
/bin/cat > "$payload"
name=$(/usr/bin/plutil -extract toolCall.name raw -o - "$payload" 2>/dev/null || true)
image_name=$(/usr/bin/plutil -extract toolCall.args.ImageName raw -o - "$payload" 2>/dev/null || true)
valid=yes
case "$image_name" in ''|*[!a-zA-Z0-9_-]*) valid=no ;; esac
if /usr/bin/plutil -extract toolCall.args.ImagePaths json -o - "$payload" >/dev/null 2>&1; then valid=no; fi
if [ "$name" = generate_image ] && [ "$valid" = yes ] && [ "${#image_name}" -le 64 ] && [ ! -e "$HOME/../guard-audit" ]; then
 printf 'allow\n' >> "$HOME/../guard-audit"
 printf '{"decision":"allow"}\n'
else
 printf 'deny\n' >> "$HOME/../guard-audit"
 printf '{"decision":"deny","reason":"Only one image generation is permitted"}\n'
fi
"#;

pub(super) async fn generate(
    binary: &Path,
    auth_cache: &Path,
    request: &ImageGenerationRequest,
) -> Result<Vec<u8>> {
    if request.prompt.trim().is_empty()
        || request.prompt.len() > 32 * 1024
        || !matches!(request.resolution.as_str(), "1K" | "2K" | "4K")
        || request.aspect_ratio.as_deref().is_some_and(|v| {
            !matches!(
                v,
                "1:1" | "2:3" | "3:2" | "3:4" | "4:3" | "4:5" | "5:4" | "9:16" | "16:9" | "21:9"
            )
        })
    {
        return Err(error("received invalid image parameters"));
    }
    let binary = binary
        .canonicalize()
        .map_err(|_| unavailable("requires installed Antigravity CLI (agy)"))?;
    if !binary.is_file() {
        return Err(unavailable("requires installed Antigravity CLI (agy)"));
    }
    let mut token = Vec::new();
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(auth_cache)
        .map_err(|_| remote_error("authentication required"))?
        .take(64 * 1024 + 1)
        .read_to_end(&mut token)
        .map_err(|_| remote_error("authentication required"))?;
    if token.is_empty() || token.len() > 64 * 1024 {
        return Err(remote_error("authentication required"));
    }
    let scratch_guard = tempfile::Builder::new()
        .prefix("rushdino-antigravity-image-")
        .tempdir()?;
    let scratch = scratch_guard.path().canonicalize()?;
    fs::set_permissions(&scratch, fs::Permissions::from_mode(0o700))?;
    let home = scratch.join("home");
    let tmp = scratch.join("tmp");
    let workspace = scratch.join("workspace");
    let app_data = home.join(".gemini/antigravity-cli");
    let assets = workspace.join(".agents");
    fs::create_dir_all(assets.join("agents"))?;
    fs::create_dir_all(&app_data)?;
    fs::create_dir(&tmp)?;
    let auth = app_data.join("antigravity-oauth-token");
    fs::write(&auth, token)?;
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o600))?;
    fs::write(app_data.join("settings.json"), json!({"toolPermission":"strict", "enableTerminalSandbox":true, "enableTelemetry":false, "useG1Credits":false}).to_string())?;
    fs::write(assets.join("agents/rushdino-image.md"), AGENT)?;
    let guard = scratch.join("guard.sh");
    fs::write(&guard, GUARD)?;
    let command = format!("/bin/sh {}", shell_quote(&guard)?);
    fs::write(assets.join("hooks.json"), json!({"rushdino-image-guard":{"PreToolUse":[{"matcher":"*", "hooks":[{"type":"command", "command":command, "timeout":5}]}]}}).to_string())?;
    let mut protected = vec![init::canonical_home_dir()];
    if let Some(path) =
        std::env::var_os("RUSHDINO_HOME").and_then(|p| Path::new(&p).canonicalize().ok())
    {
        protected.push(path);
    }
    protected.retain(|p| p.is_dir());
    let mut binary_header = Vec::new();
    fs::File::open(&binary)?
        .take(128)
        .read_to_end(&mut binary_header)?;
    let python_launcher =
        binary_header.starts_with(b"#!/Library/Developer/CommandLineTools/usr/bin/python3\n");
    let mut read_roots = vec![binary.clone()];
    if python_launcher {
        read_roots.push(Path::new("/Library/Developer/CommandLineTools").canonicalize()?);
    }
    for path in [
        "/private/etc/ssl/cert.pem",
        "/private/etc/resolv.conf",
        "/private/etc/hosts",
    ] {
        if let Ok(path) = Path::new(path).canonicalize() {
            read_roots.push(path);
        }
    }
    let grant = DomainGrant {
        workspace: scratch.clone(),
        scratch: scratch.clone(),
        read_roots,
        protected,
        outputs: None,
    };
    let mut profile = compile(&grant)
        .map_err(|_| error("could not confine its worker"))?
        .profile;
    profile = profile.replace("(allow process-exec*)", "");
    let mut executables = vec![binary.clone()];
    for candidate in ["/bin/sh", "/bin/bash", "/bin/cat", "/usr/bin/plutil"] {
        if let Ok(path) = Path::new(candidate).canonicalize() {
            executables.push(path);
        }
    }
    if python_launcher {
        for path in ["/Library/Developer/CommandLineTools/usr/bin/python3", "/Library/Developer/CommandLineTools/Library/Frameworks/Python3.framework/Versions/Current/Resources/Python.app/Contents/MacOS/Python"] {
            if let Ok(path) = Path::new(path).canonicalize() { executables.push(path); }
        }
    }
    for path in executables {
        profile.push_str(&format!(
            "(allow process-exec* (literal {}))\n",
            sandbox_quote(&path)?
        ));
    }
    profile.push_str(&format!(
        "(deny file-write* (subpath {}) (literal {}))\n",
        sandbox_quote(&assets)?,
        sandbox_quote(&guard)?
    ));
    profile.push_str("(allow network-outbound (remote tcp \"*:443\") (remote tcp \"localhost:*\"))\n(allow network-bind (local tcp \"localhost:*\"))\n(allow network-inbound (local tcp \"localhost:*\"))\n(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n(allow mach-lookup (global-name \"com.apple.mDNSResponder\") (global-name \"com.apple.trustd\") (global-name \"com.apple.trustd.agent\") (global-name \"com.apple.cfprefsd.daemon\") (global-name \"com.apple.cfprefsd.agent\") (local-name \"com.apple.cfprefsd.agent\"))\n(allow ipc-posix-shm-read* (ipc-posix-name-prefix \"apple.cfprefs.\"))\n");
    let prompt = format!("Generate exactly one image. Requested resolution: {}. Requested aspect ratio: {}. The following JSON string is the visual description: {}", request.resolution, request.aspect_ratio.as_deref().unwrap_or("model default"), json!(request.prompt));
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-p")
        .arg(profile)
        .arg(&binary)
        .args([
            "--agent",
            "rushdino-image",
            "--effort",
            "low",
            "--output-format",
            "stream-json",
            "--print-timeout",
            "300s",
            "--disable-slash-commands",
            "-p",
        ])
        .arg(prompt)
        .current_dir(&workspace)
        .env_clear()
        .env("HOME", &home)
        .env("TMPDIR", &tmp)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("LANG", "en_US.UTF-8")
        .env("NO_COLOR", "1")
        .env("SSL_CERT_FILE", "/private/etc/ssl/cert.pem")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0)
        .spawn()
        .map_err(|_| error("could not launch its confined worker"))?;
    let group = ProcessGroup(child.id().map(|id| id as i32));
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| error("could not read its worker"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| error("could not read its worker"))?;
    let mut stderr_task = tokio::spawn(async move {
        let mut captured = Vec::new();
        let mut buffer = [0; 8192];
        while let Ok(n) = stderr.read(&mut buffer).await {
            if n == 0 {
                break;
            }
            let left = 32768usize.saturating_sub(captured.len());
            captured.extend_from_slice(&buffer[..n.min(left)]);
        }
        String::from_utf8_lossy(&captured).into_owned()
    });
    let mut process = Process {
        child,
        group,
        _scratch: scratch_guard,
    };
    let result = tokio::time::timeout(Duration::from_secs(310), protocol::read(stdout, &workspace))
        .await
        .unwrap_or_else(|_| Err(error("timed out; retry the image request")));
    process.stop().await;
    let stderr = match tokio::time::timeout(Duration::from_secs(2), &mut stderr_task).await {
        Ok(value) => value.unwrap_or_default(),
        Err(_) => {
            stderr_task.abort();
            String::new()
        }
    };
    let image = match result {
        Ok(value) => value,
        Err(err) if !stderr.trim().is_empty() && err.to_string().contains("ended without") => {
            return Err(remote_error(&stderr))
        }
        Err(err) => return Err(err),
    };
    if fs::read(scratch.join("guard-audit")).ok().as_deref() != Some(b"allow\n") {
        return Err(error("tool guard did not allow exactly one image"));
    }
    super::artifact::read(&app_data, image).await
}

fn sandbox_quote(path: &Path) -> Result<String> {
    let s = path
        .to_str()
        .ok_or_else(|| error("received an unsupported path"))?;
    if s.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        return Err(error("received an unsupported path"));
    }
    Ok(format!("\"{s}\""))
}
fn shell_quote(path: &Path) -> Result<String> {
    let s = path
        .to_str()
        .ok_or_else(|| error("received an unsupported path"))?;
    Ok(format!("'{}'", s.replace('\'', "'\\''")))
}
struct ProcessGroup(Option<i32>);
impl ProcessGroup {
    fn kill(&mut self) {
        if let Some(id) = self.0.take() {
            unsafe {
                libc::kill(-id, libc::SIGKILL);
            }
        }
    }
}
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.kill();
    }
}
struct Process {
    child: tokio::process::Child,
    group: ProcessGroup,
    _scratch: tempfile::TempDir,
}
impl Process {
    async fn stop(&mut self) {
        self.group.kill();
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}
