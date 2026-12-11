//! A server reached only over SSH can be set up with the CLI alone: `init`
//! prepares the home without a prompt, and `configure` adds provider profiles
//! and keys without a terminal. Writes `$CARGO_TARGET_TMPDIR/headless_setup.json`.
//!
//! Failure modes this guards:
//! - `init` waits for a terminal, or still accepts the retired `--web`/`--no-web`;
//! - running `init` again drops profiles;
//! - a profile is written without being selected for chat, so nothing runs;
//! - an API key lands in `config.toml` instead of `credentials.toml`;
//! - an OpenAI or Anthropic API key is accepted instead of pointing at sign-in;
//! - `configure` without a terminal hangs on a prompt instead of failing;
//! - saving a TypeSafe key requires a provider or changes the chat model.
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

use rushdino_common::{config::Provider, AppConfig, CredentialsConfig};
use serde_json::json;

const TAILNET_NAME: &str = "box.tailnet-e2e.ts.net";

/// A `tailscale` that reports this machine as `TAILNET_NAME` and records `serve` calls.
fn fake_tailscale(dir: &Path) {
    let path = dir.join("tailscale");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = status ]; then echo '{{\"Self\":{{\"DNSName\":\"{TAILNET_NAME}.\"}}}}'; exit 0; fi\n\
         echo \"$@\" >> \"{}\"\n",
        dir.join("serve.log").display()
    );
    std::fs::write(&path, body).expect("write fake tailscale");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake tailscale");
    }
}

fn rushdino(home: &Path, path: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", home)
        .env("PATH", path)
        .env("RUSHDINO_ASSETS_BASE", "http://127.0.0.1:9")
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run rushdino");
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
    }
    child.wait_with_output().expect("rushdino output")
}

fn config(home: &Path) -> AppConfig {
    AppConfig::load_from_path(&home.join("config.toml")).expect("load config")
}

#[test]
fn cli_sets_up_a_headless_server() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    let bin = tempfile::tempdir().expect("empty PATH dir");
    let mut transcript = Vec::new();
    let mut run = |path: &Path, args: &[&str], stdin: Option<&str>| {
        let output = rushdino(home, path, args, stdin);
        transcript.push(json!({
            "args": args,
            "code": output.status.code(),
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr),
        }));
        output
    };

    let mut step = |args: &[&str], stdin: Option<&str>| run(bin.path(), args, stdin);
    let output = step(&["init"], None);
    assert!(output.status.success(), "{output:?}");
    assert!(home.join("credentials.toml").is_file());
    for retired in ["--web", "--no-web"] {
        let output = step(&["init", retired], None);
        assert!(!output.status.success(), "init accepted {retired}");
    }

    let output = step(&["configure"], None);
    assert!(!output.status.success(), "configure waited for a terminal");
    assert!(String::from_utf8_lossy(&output.stderr).contains("--provider"));

    let output = step(
        &[
            "configure",
            "--provider",
            "openrouter",
            "--model",
            "openrouter/auto",
            "--api-key-stdin",
        ],
        Some("sk-or-headless-e2e\n"),
    );
    assert!(output.status.success(), "{output:?}");
    let saved = config(home);
    let first = &saved.profiles[0];
    assert_eq!(first.provider_kind, Provider::OpenRouter);
    assert_eq!(
        saved
            .chat_model_choice
            .as_ref()
            .map(|c| (c.profile_id.as_str(), c.model.as_str())),
        Some((first.id.as_str(), "openrouter/auto"))
    );

    for provider in ["openai", "anthropic"] {
        let output = step(
            &["configure", "--provider", provider, "--api-key-stdin"],
            Some("sk-headless-e2e\n"),
        );
        assert!(!output.status.success(), "{provider} took an API key");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Settings › Providers"),
            "{output:?}"
        );
    }
    for flag in ["--openai-key", "--anthropic-key"] {
        let output = step(&["configure", flag, "sk-headless-e2e"], None);
        assert!(!output.status.success(), "{flag} was accepted");
    }

    let output = step(&["configure", "--provider", "vercel"], None);
    assert!(!output.status.success(), "Vercel profile without a key");
    assert!(String::from_utf8_lossy(&output.stderr).contains("--api-key-stdin"));

    let output = step(
        &["configure", "--provider", "vercel", "--api-key-stdin"],
        Some("vck-headless-e2e\n"),
    );
    assert!(output.status.success(), "{output:?}");

    let output = step(&["configure", "--typesafe-key", "ts-headless-e2e"], None);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Credentials saved."));

    let saved = config(home);
    assert_eq!(saved.profiles.len(), 2, "saving a key changed profiles");
    let vercel = saved
        .profiles
        .iter()
        .find(|p| p.provider_kind == Provider::Vercel)
        .expect("Vercel profile");
    assert_eq!(
        saved
            .chat_model_choice
            .as_ref()
            .map(|c| (c.profile_id.as_str(), c.model.as_str())),
        Some((first.id.as_str(), "openrouter/auto")),
        "adding a later profile or saving a key changed the chat model"
    );
    let credentials =
        CredentialsConfig::load_from_path(&home.join("credentials.toml")).expect("credentials");
    assert_eq!(
        credentials.profiles[&vercel.id].api_key.as_deref(),
        Some("vck-headless-e2e")
    );
    assert_eq!(
        credentials.typesafe_api_key.as_deref(),
        Some("ts-headless-e2e")
    );
    let config_text = std::fs::read_to_string(home.join("config.toml")).expect("config text");
    assert!(!config_text.contains("vck-headless-e2e"));
    assert!(!std::fs::read_to_string(home.join("credentials.toml"))
        .expect("credentials text")
        .contains("sk-headless-e2e"));
    assert!(!config_text.contains("sk-or-headless-e2e"));
    assert!(!config_text.contains("ts-headless-e2e"));
    assert!(!config_text.contains("model_selection"));
    assert!(!config_text.contains("active_provider"));

    let output = step(&["init"], None);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(config(home).profiles.len(), 2, "init dropped profiles");

    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("headless_setup.json"),
        serde_json::to_vec_pretty(&transcript).expect("transcript"),
    )
    .expect("write transcript");
}

#[test]
fn cli_sets_up_a_private_remote_server_over_tailscale() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    let no_tailscale = tempfile::tempdir().expect("empty PATH dir");
    let bin = tempfile::tempdir().expect("fake bin");
    fake_tailscale(bin.path());

    let output = rushdino(
        home,
        no_tailscale.path(),
        &["init", "--remote", "--tailnet"],
        None,
    );
    assert!(
        !output.status.success(),
        "remote --tailnet succeeded without Tailscale"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("tailscale.com/download"));

    let output = rushdino(home, bin.path(), &["init", "--remote", "--tailnet"], None);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("https://{TAILNET_NAME}")),
        "{stdout}"
    );
    assert!(stdout.contains("rushdino pair approve"), "{stdout}");

    let served = std::fs::read_to_string(bin.path().join("serve.log")).expect("serve called");
    assert_eq!(
        served.trim(),
        "serve --bg --https=443 http://127.0.0.1:28847"
    );

    let secret = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("credentials")
        .api_secret()
        .expect("api_secret")
        .to_owned();
    assert!(
        !stdout.contains(&secret),
        "init must never print api_secret"
    );
}
