//! Failure modes this guards:
//! - a colored sign-in prompt hides the page or the code from the desktop;
//! - a pasted code never reaches the CLI, or one with a line break smuggles a second line in;
//! - a cancelled or failed sign-in leaves its CLI running, or reads done;
//! - an install that put its binary somewhere RushDino never looks reads done;
//! - a second click starts a second sign-in for the same CLI;
//! - the command shown for installing by hand differs from the script Install runs, or a
//!   CLI has no page to learn how to install it.
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::*;

const CODEX_PROMPT: &str = "Welcome to Codex [v0.175.0]\n\
Follow these steps to sign in with ChatGPT using device code authorization:\n\
\n1. Open this link in your browser and sign in to your account\n \
\x1b[94mhttps://auth.openai.com/codex/device\x1b[0m\n\
\n2. Enter this one-time code \x1b[90m(expires in 15 minutes)\x1b[0m\n \
\x1b[94mABCD-EFGHI\x1b[0m\n\
\nDevice codes are a common phishing target. Never share this code.\n";

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    path
}

fn sign_in_job(program: PathBuf, home: &Path, asks_for_code: bool) -> Job {
    Job::SignIn {
        program,
        args: Vec::new(),
        home: home.to_path_buf(),
        asks_for_code,
    }
}

async fn wait_for(
    registry: &CliSetupRegistry,
    id: &str,
    done: impl Fn(&SetupView) -> bool,
) -> SetupView {
    for _ in 0..200 {
        let view = registry.get(id).expect("session");
        if done(&view) {
            return view;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out: {:?}", registry.get(id));
}

#[test]
fn reads_the_page_and_code_out_of_a_colored_prompt() {
    let text = strip_ansi(CODEX_PROMPT);
    assert!(!text.contains('\u{1b}'), "{text:?}");
    assert_eq!(
        first_url(&text).as_deref(),
        Some("https://auth.openai.com/codex/device")
    );
    assert_eq!(device_code(&text).as_deref(), Some("ABCD-EFGHI"));

    let linked =
        "see \x1b]8;;https://example.com\x1b\\https://claude.ai/oauth/authorize?a=1\x1b]8;;\x07.";
    assert_eq!(
        first_url(&strip_ansi(linked)).as_deref(),
        Some("https://claude.ai/oauth/authorize?a=1")
    );
    assert_eq!(
        device_code("Enter this one-time code\n\n  not a code!\n"),
        None
    );
    assert_eq!(first_url("no link here"), None);
}

#[test]
fn the_hand_install_command_runs_the_script_install_runs() {
    for recipe in RECIPES {
        let command = install_command(recipe.id);
        if cfg!(windows) {
            assert_eq!(command, None);
            continue;
        }
        let (url, shell) = recipe.installer;
        assert_eq!(command, Some(format!("curl -fsSL {url} | {shell}")));
    }
    assert_eq!(install_command("gh"), None);
}

#[test]
fn every_cli_links_a_guide_page() {
    for recipe in RECIPES {
        let guide = install_guide(recipe.id).expect("a guide");
        assert!(guide.starts_with("https://"), "{guide}");
    }
    assert_eq!(install_guide("gh"), None);
}

#[test]
fn only_clis_with_a_sign_in_recipe_sign_in_from_the_app() {
    for recipe in RECIPES {
        assert_eq!(
            signs_in_from_app(recipe.id),
            recipe.sign_in.is_some(),
            "{}",
            recipe.id
        );
    }
    assert!(signs_in_from_app("codex") && signs_in_from_app("claude"));
    assert!(!signs_in_from_app("opencode") && !signs_in_from_app("gh"));
}

#[tokio::test]
async fn a_device_code_sign_in_shows_the_page_and_code_then_finishes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let gate = dir.path().join("approved");
    let program = script(
        dir.path(),
        "codex",
        &format!(
            "printf '{}'\nwhile [ ! -f '{}' ]; do sleep 0.05; done\necho 'Successfully logged in'",
            CODEX_PROMPT.replace('\x1b', "\\033").replace('\n', "\\n"),
            gate.display()
        ),
    );
    let registry = CliSetupRegistry::default();
    let refreshed = Arc::new(AtomicBool::new(false));
    let flag = refreshed.clone();
    let started = registry
        .start(
            "codex",
            SetupKind::SignIn,
            sign_in_job(program.clone(), dir.path(), false),
            async move { flag.store(true, Ordering::SeqCst) },
        )
        .expect("start");
    assert_eq!(started.state, SetupState::Running);

    let waiting = wait_for(&registry, &started.id, |v| v.state == SetupState::Waiting).await;
    assert_eq!(
        waiting.url.as_deref(),
        Some("https://auth.openai.com/codex/device")
    );
    assert_eq!(waiting.code.as_deref(), Some("ABCD-EFGHI"));
    assert!(!waiting.asks_for_code);

    let again = registry
        .start(
            "codex",
            SetupKind::SignIn,
            sign_in_job(program, dir.path(), false),
            async {},
        )
        .expect("second click");
    assert_eq!(
        again.id, started.id,
        "a second click joins the running sign-in"
    );

    std::fs::write(&gate, "").expect("approve");
    let done = wait_for(&registry, &started.id, |v| v.state.is_finished()).await;
    assert_eq!(done.state, SetupState::Done, "{done:?}");
    assert!(refreshed.load(Ordering::SeqCst), "runs `after` before done");
}

#[tokio::test]
async fn a_pasted_code_reaches_the_cli_and_a_wrong_one_fails_with_its_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let program = script(
        dir.path(),
        "claude",
        "echo 'If the browser did not open, visit:'\n\
         echo 'https://claude.ai/oauth/authorize?code=true&state=abc'\n\
         printf 'Paste code here if prompted > '\n\
         read code\n\
         if [ \"$code\" = 'good#abc' ]; then echo 'Login successful.'; exit 0; fi\n\
         echo \"OAuth error: invalid code $code\" >&2\nexit 1",
    );
    let registry = CliSetupRegistry::default();
    for (code, ends) in [
        ("good#abc", SetupState::Done),
        ("bad#abc", SetupState::Failed),
    ] {
        let started = registry
            .start(
                "claude",
                SetupKind::SignIn,
                sign_in_job(program.clone(), dir.path(), true),
                async {},
            )
            .expect("start");
        assert!(started.asks_for_code);
        let waiting = wait_for(&registry, &started.id, |v| v.state == SetupState::Waiting).await;
        assert_eq!(
            waiting.url.as_deref(),
            Some("https://claude.ai/oauth/authorize?code=true&state=abc")
        );
        assert!(matches!(
            registry.send_code(&started.id, "two\nlines"),
            Err(AppError::Validation(_))
        ));
        let sent = registry
            .send_code(&started.id, &format!("  {code} "))
            .expect("send");
        assert_eq!(sent.state, SetupState::Running);
        assert!(matches!(
            registry.send_code(&started.id, code),
            Err(AppError::Conflict(_))
        ));
        let ended = wait_for(&registry, &started.id, |v| v.state.is_finished()).await;
        assert_eq!(ended.state, ends, "{ended:?}");
        if ends == SetupState::Failed {
            assert_eq!(
                ended.message.as_deref(),
                Some("OAuth error: invalid code bad#abc")
            );
        }
    }
}

#[tokio::test]
async fn cancelling_stops_the_cli() {
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("still-running");
    let program = script(
        dir.path(),
        "codex",
        &format!(
            "echo https://auth.openai.com/codex/device\nsleep 2\necho > '{}'",
            marker.display()
        ),
    );
    let registry = CliSetupRegistry::default();
    let started = registry
        .start(
            "codex",
            SetupKind::SignIn,
            sign_in_job(program, dir.path(), false),
            async {},
        )
        .expect("start");
    let cancelled = registry.cancel(&started.id).expect("cancel");
    assert_eq!(cancelled.state, SetupState::Cancelled);
    assert!(matches!(
        registry.send_code(&started.id, "x"),
        Err(AppError::Conflict(_))
    ));
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(!marker.exists(), "the CLI kept running after cancel");
    assert_eq!(
        registry.get(&started.id).expect("kept").state,
        SetupState::Cancelled
    );
    assert!(matches!(
        registry.get("no-such-session"),
        Err(AppError::NotFound(_))
    ));
}

/// Serves `body` to every request on a local port.
async fn serve_once(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    format!("http://{addr}/install.sh")
}

fn install_job(url: String, home: &Path, search: Vec<PathBuf>) -> Job {
    Job::Install {
        url,
        shell: "sh".into(),
        binary: "fakecli",
        client: reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client"),
        home: home.to_path_buf(),
        scratch: home.join("scratch"),
        probe: LocalCliProbe {
            home: home.to_path_buf(),
            search_dirs: search,
        },
    }
}

#[tokio::test]
async fn an_install_reads_done_only_when_the_binary_is_where_rushdino_looks() {
    let home = tempfile::tempdir().expect("tempdir");
    let bin = home.path().join(".local/bin");
    let url = serve_once(
        "#!/bin/sh\nmkdir -p \"$HOME/.local/bin\"\nprintf '#!/bin/sh\\n' > \"$HOME/.local/bin/fakecli\"\nchmod +x \"$HOME/.local/bin/fakecli\"\necho installed\n",
    )
    .await;
    let registry = CliSetupRegistry::default();

    let started = registry
        .start(
            "codex",
            SetupKind::Install,
            install_job(url.clone(), home.path(), vec![bin.clone()]),
            async {},
        )
        .expect("start");
    let done = wait_for(&registry, &started.id, |v| v.state.is_finished()).await;
    assert_eq!(done.state, SetupState::Done, "{done:?}");
    assert_eq!(
        done.message,
        Some(format!("Installed at {}", bin.join("fakecli").display()))
    );
    assert!(
        std::fs::read_dir(home.path().join("scratch"))
            .expect("scratch")
            .next()
            .is_none(),
        "the install script is removed after it ran"
    );

    let elsewhere = registry
        .start(
            "codex",
            SetupKind::Install,
            install_job(url, home.path(), vec![home.path().join("other")]),
            async {},
        )
        .expect("start");
    let failed = wait_for(&registry, &elsewhere.id, |v| v.state.is_finished()).await;
    assert_eq!(failed.state, SetupState::Failed);
    assert!(
        failed
            .message
            .as_deref()
            .is_some_and(|m| m.contains("not in a folder RushDino searches")),
        "{failed:?}"
    );

    let page = serve_once("<html>not found</html>").await;
    let not_script = registry
        .start(
            "claude",
            SetupKind::Install,
            install_job(page, home.path(), vec![bin]),
            async {},
        )
        .expect("start");
    let refused = wait_for(&registry, &not_script.id, |v| v.state.is_finished()).await;
    assert_eq!(refused.state, SetupState::Failed);
    assert!(
        refused
            .message
            .as_deref()
            .is_some_and(|m| m.contains("did not return an install script")),
        "{refused:?}"
    );
}
