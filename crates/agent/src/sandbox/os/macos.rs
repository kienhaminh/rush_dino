//! macOS Seatbelt (`sandbox-exec`) SBPL kernel confinement backend.

use std::{
    fs,
    path::{Path, PathBuf},
};

use rushdino_common::Result;
use tokio::process::Command;
use uuid::Uuid;

use super::runner::{ProcessGroupGuard, RawShellOutput, ShellExecRequest, truncate_utf8};
use crate::sandbox::{policy::OsPolicySpec, zones::PathRule};

const SANDBOX_EXEC_PATH: &str = "/usr/bin/sandbox-exec";

/// Executes `req` inside a dynamically generated Seatbelt SBPL profile cleaned up on drop.
pub(super) async fn execute(req: ShellExecRequest) -> Result<RawShellOutput> {
    let profile_text = build_sbpl_profile(&req.policy_spec, req.proxy_port);
    let profile_guard = ProfileFileGuard::write(&profile_text)?;

    let mut cmd = Command::new(SANDBOX_EXEC_PATH);
    cmd.arg("-f")
        .arg(profile_guard.path())
        .arg("/bin/sh")
        .arg("-c")
        .arg(&req.command)
        .current_dir(&req.cwd)
        .env_clear()
        .envs(&req.env)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);

    let child = cmd.spawn()?;
    let mut pgid_guard = ProcessGroupGuard::new(child.id());

    match tokio::time::timeout(req.timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            pgid_guard.disarm();
            let (stdout, stdout_truncated) = truncate_utf8(
                &String::from_utf8_lossy(&output.stdout),
                req.max_output_bytes,
            );
            let (stderr, stderr_truncated) = truncate_utf8(
                &String::from_utf8_lossy(&output.stderr),
                req.max_output_bytes,
            );
            Ok(RawShellOutput {
                exit_code: output.status.code(),
                stdout,
                stdout_truncated,
                stderr,
                stderr_truncated,
                timed_out: false,
                confined: true,
            })
        }
        Ok(Err(err)) => {
            pgid_guard.disarm();
            Err(err.into())
        }
        Err(_) => Ok(RawShellOutput {
            exit_code: None,
            stdout: String::new(),
            stdout_truncated: false,
            stderr: format!("command timed out after {}s", req.timeout.as_secs_f32()),
            stderr_truncated: false,
            timed_out: true,
            confined: true,
        }),
    }
}

/// Generates an Apple Seatbelt SBPL profile enforcing the 3-layer zone hierarchy.
///
/// In Apple Seatbelt, the **last matching rule wins**, so rules are emitted from lowest
/// precedence to highest precedence:
/// - Reads: allow default -> Layer 2 denies -> Layer 3 `allow_read` -> Layer 3 `deny_read` -> Layer 1 Core denies (LAST).
/// - Writes: deny default -> Zone 1 allows -> Layer 2 denies -> Layer 3 denies -> Layer 1 Core denies (LAST).
/// - Network: deny outbound -> allow only `localhost:<proxy_port>` + local unix sockets.
pub(super) fn build_sbpl_profile(spec: &OsPolicySpec, proxy_port: u16) -> String {
    let mut sbpl = String::with_capacity(4096);
    sbpl.push_str("(version 1)\n");
    sbpl.push_str("(allow default)\n\n");

    // --- READ RULES ---
    // Layer 2: Smart Secret Discovery + Presets + Generic Patterns
    for path in &spec.layer2_deny_read_paths {
        emit_path_rule(&mut sbpl, "deny", "file-read*", path);
    }
    if spec.dotenv_preset_enabled {
        sbpl.push_str(
            "(deny file-read* (require-all \
             (regex #\"/\\.env(\\.[^/]+)?$\") \
             (require-not (regex #\"/\\.env\\.(example|sample|template)$\"))))\n",
        );
    }
    if spec.generic_secret_patterns_enabled {
        sbpl.push_str("(deny file-read* (regex #\"/(id_rsa|id_ed25519)$\"))\n");
        sbpl.push_str("(deny file-read* (regex #\"\\.(pem|p12|pfx)$\"))\n");
    }

    // Layer 3: allow_read overrides Layer 2 ONLY
    for rule in &spec.layer3_allow_read {
        emit_custom_rule(&mut sbpl, "allow", "file-read*", rule);
    }

    // Layer 3: deny_read overrides allow_read
    for rule in &spec.layer3_deny_read {
        emit_custom_rule(&mut sbpl, "deny", "file-read*", rule);
    }

    // Layer 1: Core Hard-Deny read (emitted LAST so it ALWAYS wins)
    for path in &spec.layer1_deny_read_paths {
        emit_path_rule(&mut sbpl, "deny", "file-read*", path);
    }

    sbpl.push('\n');

    // --- WRITE RULES ---
    sbpl.push_str("(deny file-write*)\n");
    // Safe pseudo-devices needed by shell redirections and standard tooling.
    sbpl.push_str(
        "(allow file-write* \
         (literal \"/dev/null\") \
         (literal \"/dev/zero\") \
         (literal \"/dev/tty\") \
         (literal \"/dev/stdout\") \
         (literal \"/dev/stderr\") \
         (literal \"/dev/dtracehelper\") \
         (subpath \"/dev/fd\"))\n",
    );

    // Zone 1 writable paths (work_dir, temp_dirs, dev_caches, persisted + turn grants)
    for path in &spec.zone1_write_paths {
        emit_path_rule(&mut sbpl, "allow", "file-write*", path);
    }

    // Layer 2 secrets are never writable even inside a writable workspace/repo.
    for path in &spec.layer2_deny_read_paths {
        emit_path_rule(&mut sbpl, "deny", "file-write*", path);
    }
    if spec.dotenv_preset_enabled {
        sbpl.push_str(
            "(deny file-write* (require-all \
             (regex #\"/\\.env(\\.[^/]+)?$\") \
             (require-not (regex #\"/\\.env\\.(example|sample|template)$\"))))\n",
        );
    }
    if spec.generic_secret_patterns_enabled {
        sbpl.push_str("(deny file-write* (regex #\"/(id_rsa|id_ed25519)$\"))\n");
        sbpl.push_str("(deny file-write* (regex #\"\\.(pem|p12|pfx)$\"))\n");
    }

    // Layer 3 deny_write and deny_read
    for rule in &spec.layer3_deny_write {
        emit_custom_rule(&mut sbpl, "deny", "file-write*", rule);
    }
    for rule in &spec.layer3_deny_read {
        emit_custom_rule(&mut sbpl, "deny", "file-write*", rule);
    }

    // Layer 1 Core write-deny (emitted LAST so it ALWAYS wins over Zone 1 / grants / temp dirs!)
    for var_root in &spec.var_system_roots {
        if let Some(escaped_var) = escape_sbpl_string(&var_root.to_string_lossy()) {
            let mut clause = format!("(deny file-write* (require-all (subpath \"{escaped_var}\")");
            for exc in &spec.var_exceptions {
                if let Some(escaped_exc) = escape_sbpl_string(&exc.to_string_lossy()) {
                    clause.push_str(&format!(" (require-not (subpath \"{escaped_exc}\"))"));
                }
            }
            clause.push_str("))\n");
            sbpl.push_str(&clause);
        }
    }
    sbpl.push_str("(deny file-write* (regex #\"^(/private)?/etc/cron\"))\n");
    for path in &spec.layer1_deny_write_paths {
        emit_path_rule(&mut sbpl, "deny", "file-write*", path);
    }
    for path in &spec.layer1_deny_read_paths {
        emit_path_rule(&mut sbpl, "deny", "file-write*", path);
    }

    sbpl.push('\n');

    // --- NETWORK RULES ---
    sbpl.push_str("(deny network-outbound)\n");
    sbpl.push_str(&format!(
        "(allow network-outbound (remote ip \"localhost:{proxy_port}\"))\n"
    ));
    sbpl.push_str("(allow network-outbound (local unix))\n");

    sbpl
}

fn emit_path_rule(sbpl: &mut String, action: &str, op: &str, path: &Path) {
    let Some(escaped) = escape_sbpl_string(&path.to_string_lossy()) else {
        return;
    };
    sbpl.push_str(&format!(
        "({action} {op} (literal \"{escaped}\") (subpath \"{escaped}\"))\n"
    ));
}

fn emit_custom_rule(sbpl: &mut String, action: &str, op: &str, rule: &PathRule) {
    match rule {
        PathRule::Prefix(canonical) => {
            emit_path_rule(sbpl, action, op, canonical);
        }
        PathRule::Glob {
            pattern,
            basename_only,
        } => {
            let regex = glob_to_sbpl_regex(pattern, *basename_only);
            if let Some(escaped) = escape_sbpl_regex(&regex) {
                sbpl.push_str(&format!("({action} {op} (regex #\"{escaped}\"))\n"));
            }
        }
    }
}

fn glob_to_sbpl_regex(pattern: &str, basename_only: bool) -> String {
    let mut out = String::new();
    if basename_only {
        out.push('/');
    } else {
        out.push('^');
    }

    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            let mut next = i + 2;
            while next < chars.len() && chars[next] == '*' {
                next += 1;
            }
            if next < chars.len() && chars[next] == '/' {
                out.push_str("(.*/)?");
                i = next + 1;
            } else {
                out.push_str(".*");
                i = next;
            }
            continue;
        }
        match chars[i] {
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            c if matches!(
                c,
                '.' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|' | '\\'
            ) =>
            {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
        i += 1;
    }
    out.push('$');
    out
}

/// Escapes a regex string for safe embedding inside SBPL `#"..."` regex literals.
/// Preserves regex backslash escapes (`\.`, `\/`, `\\`) while rejecting control chars and escaping `"`.
fn escape_sbpl_regex(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let mut escaped = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c == '"' {
            escaped.push_str("\\\"");
        } else {
            escaped.push(c);
        }
    }
    Some(escaped)
}

/// Escapes a string for safe embedding inside SBPL `"..."` literals.
/// Rejects NUL or control characters to prevent SBPL injection.
fn escape_sbpl_string(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let mut escaped = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            other => escaped.push(other),
        }
    }
    Some(escaped)
}

struct ProfileFileGuard(PathBuf);

impl ProfileFileGuard {
    fn write(content: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("rushdino-sbpl-{}.sb", Uuid::new_v4()));
        fs::write(&path, content)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ProfileFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
