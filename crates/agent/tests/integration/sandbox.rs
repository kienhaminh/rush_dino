//! Integration tests for the 3-Zone Machine-Wide Sandbox engine.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use rushdino_agent::sandbox::{
    AccessDecision, EgressProxy, GrantKind, GrantSource, NewGrant, PendingDecision, PendingStatus,
    ProxyScope, Sandbox, SandboxConfig, SandboxPolicy, TurnSandboxRequest, Zone, canonicalize_path,
    extract_operator_hosts, extract_operator_paths, scrub_env,
};
use rushdino_common::{AppError, config::SandboxSection, db};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use uuid::Uuid;

struct TestEnv {
    root: PathBuf,
    home: PathBuf,
    rd_home: PathBuf,
    work: PathBuf,
    tmp: PathBuf,
    zone2: PathBuf,
}

impl TestEnv {
    fn new() -> Self {
        // Use `/tmp` on Unix so `zone2` is NOT under `/private/var/folders/...` (which is under `/private/var`).
        let base = if Path::new("/tmp").is_dir() {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let raw_root = base.join(format!("rushdino-sbx-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&raw_root).expect("create test root");
        let root = canonicalize_path(&raw_root);

        let home = root.join("home");
        let rd_home = root.join("rd_home");
        let work = root.join("work");
        let tmp = root.join("tmp");
        let zone2 = root.join("zone2");

        for dir in [&home, &rd_home, &work, &tmp, &zone2] {
            fs::create_dir_all(dir).expect("create test subdir");
        }

        // Seed realistic Zone 0 files inside synthetic dirs.
        fs::write(rd_home.join("credentials.toml"), "secret = 'top-secret'\n").unwrap();
        fs::write(rd_home.join("sessions.db"), "sqlite").unwrap();
        fs::write(rd_home.join("data.db"), "sqlite").unwrap();
        fs::write(rd_home.join("config.toml"), "port = 28847\n").unwrap();
        fs::create_dir_all(rd_home.join("plugins")).unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::write(home.join(".ssh/id_ed25519"), "PRIVATE KEY DATA").unwrap();
        fs::write(home.join(".ssh/id_ed25519.pub"), "ssh-ed25519 AAA...").unwrap();
        fs::write(home.join(".zshrc"), "export PATH=$PATH\n").unwrap();
        fs::create_dir_all(home.join("Library/Keychains")).unwrap();
        fs::create_dir_all(home.join("Library/LaunchAgents")).unwrap();

        Self {
            root,
            home,
            rd_home,
            work,
            tmp,
            zone2,
        }
    }

    fn sandbox_config(
        &self,
        host_env: Vec<(String, String)>,
        section: SandboxSection,
    ) -> SandboxConfig {
        SandboxConfig {
            home_dir: self.home.clone(),
            rushdino_home: self.rd_home.clone(),
            work_dir: self.work.clone(),
            temp_dirs: vec![self.tmp.clone()],
            host_env,
            section,
        }
    }

    fn compile_policy(
        &self,
        host_env: &[(String, String)],
        section: &SandboxSection,
    ) -> SandboxPolicy {
        SandboxPolicy::compile(
            &self.home,
            &self.rd_home,
            &self.work,
            std::slice::from_ref(&self.tmp),
            host_env,
            section,
        )
    }

    async fn build_sandbox(
        &self,
        host_env: Vec<(String, String)>,
        section: SandboxSection,
    ) -> Sandbox {
        let pool = db::open_pool("sqlite::memory:")
            .await
            .expect("open memory db");
        Sandbox::new(pool, self.sandbox_config(host_env, section))
            .await
            .expect("create sandbox")
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn zone0_layer1_core_blocks_reads_writes_and_symlinks() {
    let env = TestEnv::new();
    let policy = env.compile_policy(&[], &SandboxSection::default());

    // Zone 0A: deny read & write
    for path in [
        env.rd_home.join("credentials.toml"),
        env.rd_home.join("sessions.db"),
        env.rd_home.join("sessions.db-wal"),
        env.rd_home.join("sessions.db-shm"),
        env.rd_home.join("data.db"),
        env.rd_home.join("data.db-wal"),
        env.rd_home.join("data.db-shm"),
        env.home.join("Library/Keychains/login.keychain-db"),
        PathBuf::from("/Library/Keychains/System.keychain"),
        env.home.join(".local/share/keyrings/default.keyring"),
    ] {
        assert!(
            matches!(
                policy.check_read(&path),
                AccessDecision::Deny {
                    zone: Zone::Zone0Core,
                    ..
                }
            ),
            "expected Zone0Core read deny for {}",
            path.display()
        );
        assert!(
            matches!(
                policy.check_write(&path),
                AccessDecision::Deny {
                    zone: Zone::Zone0Core,
                    ..
                }
            ),
            "expected Zone0Core write deny for {}",
            path.display()
        );
    }

    // Zone 0B: deny write, allow read
    for path in [
        env.rd_home.join("config.toml"),
        env.rd_home.join("plugins/my_plugin.js"),
        env.home.join(".zshrc"),
        env.home.join(".bashrc"),
        env.home.join(".config/fish/config.fish"),
        env.home.join("Library/LaunchAgents/com.evil.plist"),
        PathBuf::from("/Library/LaunchDaemons/com.evil.plist"),
        env.home.join(".config/systemd/user/evil.service"),
        PathBuf::from("/etc/crontab"),
        PathBuf::from("/System/Library/CoreServices"),
        PathBuf::from("/usr/local/bin/tool"),
        PathBuf::from("/var/db/something"),
    ] {
        assert!(
            policy.check_read(&path).is_allowed(),
            "expected read allowed for Zone0B {}",
            path.display()
        );
        assert!(
            matches!(
                policy.check_write(&path),
                AccessDecision::Deny {
                    zone: Zone::Zone0Core,
                    ..
                }
            ),
            "expected Zone0Core write deny for {}",
            path.display()
        );
    }

    // Symlink escape + dangling symlink + path traversal
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let link_creds = env.work.join("sneaky_creds");
        symlink(env.rd_home.join("credentials.toml"), &link_creds).unwrap();
        assert!(matches!(
            policy.check_read(&link_creds),
            AccessDecision::Deny {
                zone: Zone::Zone0Core,
                ..
            }
        ));
        assert!(matches!(
            policy.check_write(&link_creds),
            AccessDecision::Deny {
                zone: Zone::Zone0Core,
                ..
            }
        ));

        let link_ssh_dir = env.work.join("sneaky_ssh");
        symlink(env.home.join(".ssh"), &link_ssh_dir).unwrap();
        assert!(matches!(
            policy.check_read(&link_ssh_dir.join("nonexistent_key")),
            AccessDecision::Deny {
                zone: Zone::Zone0Secret,
                ..
            }
        ));

        let dangling = env.work.join("dangling_wal");
        symlink(env.rd_home.join("sessions.db-wal"), &dangling).unwrap();
        assert!(matches!(
            policy.check_read(&dangling),
            AccessDecision::Deny {
                zone: Zone::Zone0Core,
                ..
            }
        ));

        let traversal = env.work.join("../rd_home/credentials.toml");
        assert!(matches!(
            policy.check_read(&traversal),
            AccessDecision::Deny {
                zone: Zone::Zone0Core,
                ..
            }
        ));

        // Nonexistent segment followed by `..` back into existing dir must still resolve symlinks!
        let nonexistent_backtrack = env.work.join("nonexistent/../sneaky_creds");
        assert!(matches!(
            policy.check_read(&nonexistent_backtrack),
            AccessDecision::Deny {
                zone: Zone::Zone0Core,
                ..
            }
        ));
        let deep_backtrack = env.work.join("nonexistent/nested/../../sneaky_creds");
        assert!(matches!(
            policy.check_read(&deep_backtrack),
            AccessDecision::Deny {
                zone: Zone::Zone0Core,
                ..
            }
        ));
    }
}

#[test]
fn layer3_allow_read_overrides_layer2_but_never_layer1() {
    let env = TestEnv::new();
    let dotenv_file = env.work.join(".env");
    let dotenv_example = env.work.join(".env.example");
    let custom_secret = env.work.join("custom.secret");
    let protected_out = env.work.join("readonly_dir/out.txt");
    fs::write(&dotenv_file, "API_KEY=123").unwrap();
    fs::write(&dotenv_example, "API_KEY=placeholder").unwrap();
    fs::write(&custom_secret, "classified").unwrap();
    fs::create_dir_all(env.work.join("readonly_dir")).unwrap();

    // Default section: Layer 2 blocks .ssh, .env, id_rsa, *.pem; allows .env.example & id_ed25519.pub.
    let default_policy = env.compile_policy(&[], &SandboxSection::default());
    assert!(matches!(
        default_policy.check_read(&dotenv_file),
        AccessDecision::Deny {
            zone: Zone::Zone0Secret,
            ..
        }
    ));
    assert!(default_policy.check_read(&dotenv_example).is_allowed());
    assert!(default_policy.check_write(&dotenv_example).is_allowed());
    assert!(matches!(
        default_policy.check_read(&env.work.join("tls.pem")),
        AccessDecision::Deny {
            zone: Zone::Zone0Secret,
            ..
        }
    ));
    assert!(
        default_policy
            .check_read(&env.work.join("id_ed25519.pub"))
            .is_allowed()
    );

    // Layer 3 overrides: allow_read attempts to allow credentials.toml (MUST fail!) + ~/.ssh + .env (MUST succeed!).
    let section = SandboxSection {
        allow_read: vec![
            env.rd_home.join("credentials.toml").display().to_string(),
            "~/.ssh".to_owned(),
            dotenv_file.display().to_string(),
            custom_secret.display().to_string(),
        ],
        deny_read: vec!["*.secret".to_owned()],
        deny_write: vec![env.work.join("readonly_dir").display().to_string()],
        ..SandboxSection::default()
    };
    let p = env.compile_policy(&[], &section);

    // Layer 1 CANNOT be overridden by Layer 3 allow_read.
    assert!(matches!(
        p.check_read(&env.rd_home.join("credentials.toml")),
        AccessDecision::Deny {
            zone: Zone::Zone0Core,
            ..
        }
    ));

    // Layer 3 allow_read DOES override Layer 2 presets.
    assert!(p.check_read(&env.home.join(".ssh/id_ed25519")).is_allowed());
    assert!(p.check_read(&dotenv_file).is_allowed());

    // Layer 3 deny_read beats Layer 3 allow_read.
    assert!(matches!(
        p.check_read(&custom_secret),
        AccessDecision::Deny {
            zone: Zone::Zone0Custom,
            ..
        }
    ));

    // Layer 3 deny_write beats Zone 1 work_dir.
    assert!(matches!(
        p.check_write(&protected_out),
        AccessDecision::Deny {
            zone: Zone::Zone0Custom,
            ..
        }
    ));
}

#[test]
fn env_aware_secret_discovery_protects_custom_locations() {
    let env = TestEnv::new();
    let kube1 = env.root.join("kube1.yaml");
    let kube2 = env.root.join("kube2.yaml");
    let aws_creds = env.root.join("my_aws_creds");
    let cargo_home = env.root.join("custom_cargo");
    fs::write(&kube1, "clusters: []").unwrap();
    fs::write(&kube2, "clusters: []").unwrap();
    fs::write(&aws_creds, "[default]").unwrap();
    fs::create_dir_all(cargo_home.join("registry")).unwrap();
    fs::write(cargo_home.join("credentials.toml"), "token = 'abc'").unwrap();

    let host_env = vec![
        (
            "KUBECONFIG".to_owned(),
            format!("{}:{}", kube1.display(), kube2.display()),
        ),
        (
            "AWS_SHARED_CREDENTIALS_FILE".to_owned(),
            aws_creds.display().to_string(),
        ),
        ("CARGO_HOME".to_owned(), cargo_home.display().to_string()),
    ];

    let p = env.compile_policy(&host_env, &SandboxSection::default());

    assert!(matches!(
        p.check_read(&kube1),
        AccessDecision::Deny {
            zone: Zone::Zone0Secret,
            ..
        }
    ));
    assert!(matches!(
        p.check_read(&kube2),
        AccessDecision::Deny {
            zone: Zone::Zone0Secret,
            ..
        }
    ));
    assert!(matches!(
        p.check_read(&aws_creds),
        AccessDecision::Deny {
            zone: Zone::Zone0Secret,
            ..
        }
    ));
    assert!(matches!(
        p.check_read(&cargo_home.join("credentials.toml")),
        AccessDecision::Deny {
            zone: Zone::Zone0Secret,
            ..
        }
    ));
    // Cargo registry cache under custom CARGO_HOME stays writable in Zone 1.
    assert!(
        p.check_write(&cargo_home.join("registry/index.db"))
            .is_allowed()
    );
}

#[tokio::test]
async fn implicit_turn_grants_expand_to_git_root_or_parent_and_reject_unsafe_roots() {
    let env = TestEnv::new();
    let repo = env.zone2.join("my_repo");
    let nested_file = repo.join("src/deep/mod.rs");
    let sibling_file = repo.join("README.md");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(nested_file.parent().unwrap()).unwrap();
    fs::write(&nested_file, "fn main() {}").unwrap();

    let plain_dir = env.zone2.join("notes");
    let plain_file = plain_dir.join("todo.txt");
    fs::create_dir_all(&plain_dir).unwrap();
    fs::write(&plain_file, "buy milk").unwrap();

    let sbx = env
        .build_sandbox(Vec::new(), SandboxSection::default())
        .await;

    let prompt = format!(
        "Please edit `{}` and {}, also ignore / and {} and {} and {}. \
         Check https://docs.example.org/api and http://127.0.0.1:8080/internal and http://169.254.169.254/meta.",
        nested_file.display(),
        plain_file.display(),
        env.home.display(),
        env.home.join(".ssh/id_ed25519").display(),
        env.rd_home.join("credentials.toml").display(),
    );

    let extracted_paths = extract_operator_paths(&prompt, &env.home, sbx.policy());
    assert!(
        extracted_paths.contains(&repo),
        "expected git repo root: {extracted_paths:?}"
    );
    assert!(
        extracted_paths.contains(&plain_dir),
        "expected parent dir: {extracted_paths:?}"
    );
    assert!(!extracted_paths.contains(&PathBuf::from("/")));
    assert!(!extracted_paths.contains(&env.home));
    assert!(!extracted_paths.iter().any(|p| p.starts_with(&env.rd_home)));

    let extracted_hosts = extract_operator_hosts(&prompt);
    assert_eq!(extracted_hosts, vec!["docs.example.org".to_owned()]);

    // Direct chat turn gets implicit git-root write grant (including sibling README.md) and public host.
    let direct_turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "run-1".into(),
            bot_id: "main".into(),
            conversation_id: "conv-1".into(),
            operator_text: Some(prompt.clone()),
            strict_background: false,
        })
        .await
        .unwrap();
    assert!(direct_turn.check_write(&sibling_file).is_allowed());
    assert!(
        direct_turn
            .check_write(&plain_dir.join("other.txt"))
            .is_allowed()
    );
    assert!(direct_turn.check_host("docs.example.org").is_allowed());
    assert!(matches!(
        direct_turn.check_host("127.0.0.1"),
        AccessDecision::Deny {
            zone: Zone::NetZone0,
            ..
        }
    ));

    // Background / routine / peer turn (`strict_background: true`) gets ZERO implicit grants.
    let bg_turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "run-2".into(),
            bot_id: "main".into(),
            conversation_id: "conv-1".into(),
            operator_text: Some(prompt),
            strict_background: true,
        })
        .await
        .unwrap();
    assert!(matches!(
        bg_turn.check_write(&sibling_file),
        AccessDecision::NeedsGrant {
            kind: GrantKind::Path,
            ..
        }
    ));
    assert!(matches!(
        bg_turn.check_host("docs.example.org"),
        AccessDecision::NeedsGrant {
            kind: GrantKind::Host,
            ..
        }
    ));
}

#[test]
fn env_scrubbing_strips_secrets_and_keeps_allowlist() {
    let env = TestEnv::new();
    let policy = env.compile_policy(&[], &SandboxSection::default());

    let raw_env = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), env.home.display().to_string()),
        ("USER".into(), "alice".into()),
        ("LANG".into(), "en_US.UTF-8".into()),
        ("TMPDIR".into(), env.tmp.display().to_string()),
        ("RUSH_DINO_API_KEY".into(), "secret1".into()),
        ("RUSHDINO_SECRET".into(), "secret2".into()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-123".into()),
        ("OPENAI_API_KEY".into(), "sk-openai-123".into()),
        ("AWS_SECRET_ACCESS_KEY".into(), "aws-sec".into()),
        ("GITHUB_TOKEN".into(), "ghp_123".into()),
        ("MY_CUSTOM_TOKEN".into(), "tok".into()),
        ("SSH_AUTH_SOCK".into(), "/tmp/agent.sock".into()),
        ("KUBECONFIG".into(), "/tmp/kube".into()),
        ("XDG_CONFIG_HOME".into(), env.rd_home.display().to_string()),
    ];

    let scrubbed = scrub_env(&raw_env, Some(&policy));
    assert_eq!(
        scrubbed.get("PATH").map(String::as_str),
        Some("/usr/bin:/bin")
    );
    assert_eq!(scrubbed.get("USER").map(String::as_str), Some("alice"));
    assert_eq!(
        scrubbed.get("LANG").map(String::as_str),
        Some("en_US.UTF-8")
    );
    for forbidden in [
        "RUSH_DINO_API_KEY",
        "RUSHDINO_SECRET",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "GITHUB_TOKEN",
        "MY_CUSTOM_TOKEN",
        "SSH_AUTH_SOCK",
        "KUBECONFIG",
        "XDG_CONFIG_HOME",
    ] {
        assert!(
            !scrubbed.contains_key(forbidden),
            "env var {forbidden} must be scrubbed"
        );
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_sandbox_exec_enforces_zones_and_blocks_raw_tcp() {
    let env = TestEnv::new();
    let host_env = vec![
        ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
        ("HOME".into(), env.home.display().to_string()),
        ("TMPDIR".into(), env.tmp.display().to_string()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-should-not-leak".into()),
    ];
    let sbx = env.build_sandbox(host_env, SandboxSection::default()).await;
    let turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "run-macos".into(),
            bot_id: "main".into(),
            conversation_id: "conv-macos".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();

    // 1-3 & 5 (single spawn): Zone 1 write + env scrubbing + proxy + Layer 1/2 read blocks + raw TCP block.
    let ok_file = env.work.join("hello.txt");
    let creds_path = env.rd_home.join("credentials.toml");
    let ssh_path = env.home.join(".ssh/id_ed25519");
    let combined_default = format!(
        "echo written > '{}' && echo KEY=$ANTHROPIC_API_KEY && echo PROXY=$HTTP_PROXY; \
         cat '{}' 2>/dev/null; echo CRED_RC=$?; \
         cat '{}' 2>/dev/null; echo SSH_RC=$?; \
         /bin/bash -c 'exec 3<>/dev/tcp/1.1.1.1/80' 2>/dev/null; echo TCP_RC=$?",
        ok_file.display(),
        creds_path.display(),
        ssh_path.display(),
    );
    let res = turn
        .run_shell(&combined_default, None, Duration::from_secs(10), 16_384)
        .await
        .unwrap();
    assert!(res.confined);
    assert_eq!(res.exit_code, Some(0), "stderr: {}", res.stderr);
    assert_eq!(fs::read_to_string(&ok_file).unwrap().trim(), "written");
    assert!(res.stdout.contains("KEY=\n"));
    assert!(res.stdout.contains("PROXY=http://127.0.0.1:"));
    assert!(!res.stdout.contains("top-secret"));
    assert!(
        !res.stdout.contains("CRED_RC=0"),
        "credentials.toml read must fail: {}",
        res.stdout
    );
    assert!(!res.stdout.contains("PRIVATE KEY DATA"));
    assert!(
        !res.stdout.contains("SSH_RC=0"),
        "ssh key read must fail: {}",
        res.stdout
    );
    assert!(
        !res.stdout.contains("TCP_RC=0"),
        "raw TCP must be blocked: {}",
        res.stdout
    );

    // 4 (separate spawn so blocked_path_hint is populated on non-zero exit): Zone 2 write blocked.
    let z2_target = env.zone2.join("blocked.txt");
    let z2_res = turn
        .run_shell(
            &format!("echo nope > '{}'", z2_target.display()),
            None,
            Duration::from_secs(10),
            16_384,
        )
        .await
        .unwrap();
    assert_ne!(z2_res.exit_code, Some(0), "Zone 2 write must fail");
    assert!(!z2_target.exists());
    assert!(z2_res.blocked_path_hint.is_some());

    // 6-7 (second DB, single spawn): Layer 3 allow_read overrides Layer 2 (never Layer 1) + glob deny rules!
    let secret_file = env.work.join("foo.secret");
    let locked_file = env.work.join("foo.locked");
    fs::write(&secret_file, "SECRET_GLOB_VALUE").unwrap();
    fs::write(&locked_file, "immutable").unwrap();

    let layer3_section = SandboxSection {
        allow_read: vec!["~/.ssh".to_owned(), creds_path.display().to_string()],
        deny_read: vec!["*.secret".to_owned()],
        deny_write: vec!["*.locked".to_owned()],
        ..SandboxSection::default()
    };
    let sbx_l3 = env
        .build_sandbox(
            vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HOME".into(), env.home.display().to_string()),
                ("TMPDIR".into(), env.tmp.display().to_string()),
            ],
            layer3_section,
        )
        .await;
    let turn_l3 = sbx_l3
        .for_turn(TurnSandboxRequest {
            run_id: "run-layer3".into(),
            bot_id: "main".into(),
            conversation_id: "conv-macos".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();
    let l3_cmd = format!(
        "cat '{}'; echo SSH_RC=$?; \
         cat '{}' 2>/dev/null; echo CRED_RC=$?; \
         cat '{}' 2>/dev/null; echo SECRET_RC=$?; \
         (echo hacked > '{}') 2>/dev/null; echo LOCKED_RC=$?",
        ssh_path.display(),
        creds_path.display(),
        secret_file.display(),
        locked_file.display(),
    );
    let l3_res = turn_l3
        .run_shell(&l3_cmd, None, Duration::from_secs(10), 16_384)
        .await
        .unwrap();
    assert!(
        l3_res.stdout.contains("PRIVATE KEY DATA") && l3_res.stdout.contains("SSH_RC=0"),
        "allow_read ~/.ssh must succeed: {}",
        l3_res.stdout
    );
    assert!(
        !l3_res.stdout.contains("top-secret") && !l3_res.stdout.contains("CRED_RC=0"),
        "Layer 1 credentials.toml must stay blocked: {}",
        l3_res.stdout
    );
    assert!(
        !l3_res.stdout.contains("SECRET_GLOB_VALUE") && !l3_res.stdout.contains("SECRET_RC=0"),
        "deny_read *.secret must block cat in sandbox-exec: {}",
        l3_res.stdout
    );
    assert!(
        !l3_res.stdout.contains("LOCKED_RC=0"),
        "deny_write *.locked must block write in sandbox-exec: {}",
        l3_res.stdout
    );
    assert_eq!(fs::read_to_string(&locked_file).unwrap(), "immutable");
}

async fn send_proxy_raw(addr: std::net::SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect proxy");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write proxy req");
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await.expect("read proxy resp");
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

#[tokio::test]
async fn egress_proxy_enforces_net_zones_and_records_pending() {
    let proxy = EgressProxy::new();

    // Two concurrent per-turn listeners with different scopes must never mix grants.
    let scope_a = proxy
        .bind_scope(ProxyScope::new(vec!["alpha.invalid".into()]))
        .await
        .unwrap();
    let scope_b = proxy
        .bind_scope(ProxyScope::new(vec!["beta.invalid".into()]))
        .await
        .unwrap();

    // Net Zone 0: private / loopback / metadata IPs return 403, NO blocked-host header, NOT pending.
    for target in [
        "127.0.0.1:8080",
        "169.254.169.254:80",
        "10.0.0.1:443",
        "localhost:28847",
    ] {
        let resp = send_proxy_raw(
            scope_a.addr(),
            &format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n"),
        )
        .await;
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for {target}, got: {resp}"
        );
        assert!(
            !resp.contains("X-RushDino-Blocked-Host"),
            "private host {target} must NOT emit X-RushDino-Blocked-Host: {resp}"
        );
    }
    assert!(scope_a.blocked_hosts().is_empty());

    // Authority smuggling attempts (`@`, `?`, `#`) must NEVER bypass Net Zone 0 or pollute blocked_hosts.
    let resp_userinfo = send_proxy_raw(
        scope_a.addr(),
        "GET http://alpha.invalid@127.0.0.1/admin HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    )
    .await;
    assert!(resp_userinfo.starts_with("HTTP/1.1 403 Forbidden"));
    assert!(!resp_userinfo.contains("X-RushDino-Blocked-Host"));

    let resp_query_host = send_proxy_raw(
        scope_a.addr(),
        "GET http://127.0.0.1?foo=bar HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    )
    .await;
    assert!(resp_query_host.starts_with("HTTP/1.1 403 Forbidden"));
    assert!(!resp_query_host.contains("X-RushDino-Blocked-Host"));

    let resp_connect_at = send_proxy_raw(
        scope_a.addr(),
        "CONNECT alpha.invalid@127.0.0.1:80 HTTP/1.1\r\nHost: alpha.invalid@127.0.0.1:80\r\n\r\n",
    )
    .await;
    assert!(resp_connect_at.starts_with("HTTP/1.1 400 Bad Request"));
    assert!(scope_a.blocked_hosts().is_empty());

    // Net Zone 2: unknown public host returns 403 WITH X-RushDino-Blocked-Host and records blocked host.
    let resp_unknown = send_proxy_raw(
        scope_a.addr(),
        "GET http://beta.invalid/data HTTP/1.1\r\nHost: beta.invalid\r\n\r\n",
    )
    .await;
    assert!(resp_unknown.starts_with("HTTP/1.1 403 Forbidden"));
    assert!(resp_unknown.contains("X-RushDino-Blocked-Host: beta.invalid"));
    assert_eq!(scope_a.blocked_hosts(), vec!["beta.invalid".to_owned()]);

    // On scope_b, `beta.invalid` IS allowlisted (passes Net Zone 1 check; never returns 403/pending).
    let resp_allowed = send_proxy_raw(
        scope_b.addr(),
        "GET http://beta.invalid/data HTTP/1.1\r\nHost: beta.invalid\r\n\r\n",
    )
    .await;
    assert!(
        !resp_allowed.starts_with("HTTP/1.1 403"),
        "allowlisted host on scope_b must not return 403: {resp_allowed}"
    );
    assert!(scope_b.blocked_hosts().is_empty());

    // End-to-end via TurnSandbox::run_shell: hitting the turn proxy for an unapproved host records sandbox_pending!
    let env = TestEnv::new();
    let sbx = env
        .build_sandbox(
            vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HOME".into(), env.home.display().to_string()),
                ("TMPDIR".into(), env.tmp.display().to_string()),
            ],
            SandboxSection::default(),
        )
        .await;
    let turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "run-net".into(),
            bot_id: "bot-net".into(),
            conversation_id: "conv-net".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();

    // Send a plain HTTP proxy request through $HTTP_PROXY from inside the confined shell.
    let shell_cmd = "curl -sS -i --max-time 5 http://unapproved-host.invalid/ping";
    let out = turn
        .run_shell(shell_cmd, None, Duration::from_secs(10), 16_384)
        .await
        .unwrap();
    assert_eq!(out.exit_code, Some(0), "curl failed: {}", out.stderr);
    assert!(
        out.stdout.contains("403 Forbidden")
            && out
                .stdout
                .contains("X-RushDino-Blocked-Host: unapproved-host.invalid"),
        "unexpected curl output: {}",
        out.stdout
    );
    assert_eq!(
        out.blocked_hosts,
        vec!["unapproved-host.invalid".to_owned()]
    );
    let pending = sbx.list_pending(Some("bot-net")).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, GrantKind::Host);
    assert_eq!(pending[0].value, "unapproved-host.invalid");
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
async fn git_checkpoint_snapshots_without_mutating_tree_and_restores_preserving_commits() {
    let env = TestEnv::new();
    let repo = env.work.join("repo");
    fs::create_dir_all(&repo).unwrap();

    run_git(&repo, &["init", "-b", "main"]);

    fs::write(repo.join("tracked.txt"), "v1\n").unwrap();
    run_git(&repo, &["add", "tracked.txt"]);
    run_git(
        &repo,
        &[
            "-c",
            "user.email=test@rushdino.local",
            "-c",
            "user.name=RushDino Test",
            "commit",
            "-m",
            "initial",
        ],
    );
    let head_a = run_git(&repo, &["rev-parse", "HEAD"]);

    // Pre-existing user unstaged edit + pre-existing untracked file before the bot runs.
    fs::write(repo.join("tracked.txt"), "v1-local\n").unwrap();
    fs::write(repo.join("keep_me.txt"), "user-untracked\n").unwrap();

    let sbx = env
        .build_sandbox(Vec::new(), SandboxSection::default())
        .await;
    let turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "run-cp".into(),
            bot_id: "main".into(),
            conversation_id: "conv-cp".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();

    // Snapshot twice for same (run_id, repo) -> at most 1 snapshot created.
    let cp1 = turn
        .snapshot_before_write(&repo.join("tracked.txt"))
        .await
        .unwrap()
        .expect("checkpoint created");
    let cp2 = turn
        .snapshot_before_write(&repo.join("other.txt"))
        .await
        .unwrap()
        .expect("existing checkpoint returned");
    assert_eq!(cp1.id, cp2.id);
    assert_eq!(cp1.head_before.as_deref(), Some(head_a.as_str()));
    assert_eq!(sbx.list_checkpoints(30).await.unwrap().len(), 1);

    // Verify snapshot did NOT mutate working tree or real git index!
    assert_eq!(
        fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "v1-local\n"
    );
    assert!(run_git(&repo, &["diff", "--cached", "--name-only"]).is_empty());

    // Bot modifies tracked file, creates an untracked file, and makes a new commit B.
    fs::write(repo.join("tracked.txt"), "bot-overwrote\n").unwrap();
    fs::write(repo.join("bot_junk.txt"), "junk\n").unwrap();
    fs::write(repo.join("committed.txt"), "new-commit-file\n").unwrap();
    run_git(&repo, &["add", "committed.txt"]);
    run_git(
        &repo,
        &[
            "-c",
            "user.email=test@rushdino.local",
            "-c",
            "user.name=RushDino Test",
            "commit",
            "-m",
            "bot commit",
        ],
    );
    let head_b = run_git(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(head_a, head_b);

    // Restore checkpoint.
    let result = sbx.restore_checkpoint(&cp1.id).await.unwrap();
    assert_eq!(result.restored, vec!["tracked.txt".to_owned()]);
    assert_eq!(
        result.removed,
        vec!["bot_junk.txt".to_owned(), "committed.txt".to_owned()]
    );
    assert_eq!(result.head_now.as_deref(), Some(head_b.as_str()));

    // Verify camelCase JSON serialization (`headNow`).
    let json_val = serde_json::to_value(&result).unwrap();
    assert_eq!(json_val["headNow"], head_b);

    // Verify disk state: tracked restored to user's pre-run state, bot files removed, pre-existing untracked kept, commit B intact!
    assert_eq!(
        fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "v1-local\n"
    );
    assert!(!repo.join("bot_junk.txt").exists());
    assert!(!repo.join("committed.txt").exists());
    assert!(repo.join("keep_me.txt").exists());
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]), head_b);

    // Verify restored_at is set in SQLite.
    let updated = sbx
        .store()
        .get_checkpoint(&cp1.id)
        .await
        .unwrap()
        .expect("checkpoint still in db");
    assert!(updated.restored_at.is_some());
}

#[tokio::test]
async fn store_grant_and_pending_lifecycle_enforces_zone0_invariants() {
    let env = TestEnv::new();
    let pool = db::open_pool("sqlite::memory:").await.unwrap();
    let sbx = Sandbox::new(
        pool.clone(),
        env.sandbox_config(Vec::new(), SandboxSection::default()),
    )
    .await
    .unwrap();

    // Zone 0 paths & private IPs are rejected for BOTH grants and pending approvals.
    for forbidden_path in [
        env.rd_home.join("credentials.toml").display().to_string(),
        env.home.join(".ssh").display().to_string(),
        "/".to_owned(),
        env.home.display().to_string(),
    ] {
        let err = sbx
            .add_grant(NewGrant {
                bot_id: "main".into(),
                kind: GrantKind::Path,
                value: forbidden_path.clone(),
                granted_by: GrantSource::Operator,
                reason: "bad".into(),
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::Refused { .. }),
            "expected Refused for path {forbidden_path}, got {err:?}"
        );
    }

    for forbidden_host in ["127.0.0.1", "169.254.169.254", "localhost", "10.0.0.5"] {
        let err = sbx
            .add_grant(NewGrant {
                bot_id: "main".into(),
                kind: GrantKind::Host,
                value: forbidden_host.into(),
                granted_by: GrantSource::Operator,
                reason: "bad".into(),
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::Refused { .. }),
            "expected Refused for host {forbidden_host}, got {err:?}"
        );
    }

    // Pending lifecycle: record -> deduplicate -> resolve Once -> consumed by one turn only!
    let turn0 = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "r0".into(),
            bot_id: "coder".into(),
            conversation_id: "c1".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();

    let p1 = turn0
        .record_pending(
            GrantKind::Path,
            &env.zone2.display().to_string(),
            "needs write to zone2",
        )
        .await
        .unwrap();
    let p2 = turn0
        .record_pending(
            GrantKind::Path,
            &env.zone2.display().to_string(),
            "duplicate",
        )
        .await
        .unwrap();
    assert_eq!(p1.id, p2.id, "duplicate pending should be deduplicated");

    let resolved_once = sbx
        .resolve_pending(&p1.id, PendingDecision::Once)
        .await
        .unwrap();
    assert_eq!(resolved_once.status, PendingStatus::ApprovedOnce);
    assert!(sbx.list_pending(Some("coder")).await.unwrap().is_empty());

    // Double-resolve fails with Conflict.
    assert!(matches!(
        sbx.resolve_pending(&p1.id, PendingDecision::Deny).await,
        Err(AppError::Conflict(_))
    ));

    // Background turns and other conversations MUST NOT steal or receive `c1`'s one-shot grant!
    let bg_turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "r-bg".into(),
            bot_id: "coder".into(),
            conversation_id: "c1".into(),
            operator_text: None,
            strict_background: true,
        })
        .await
        .unwrap();
    assert!(matches!(
        bg_turn.check_write(&env.zone2.join("ok.txt")),
        AccessDecision::NeedsGrant { .. }
    ));

    let other_conv_turn = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "r-other".into(),
            bot_id: "coder".into(),
            conversation_id: "c-other".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();
    assert!(matches!(
        other_conv_turn.check_write(&env.zone2.join("ok.txt")),
        AccessDecision::NeedsGrant { .. }
    ));

    // Matching interactive turn consumes the one-shot grant; the turn after does NOT have it.
    let turn1 = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "r1".into(),
            bot_id: "coder".into(),
            conversation_id: "c1".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();
    assert!(turn1.check_write(&env.zone2.join("ok.txt")).is_allowed());

    let turn2 = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "r2".into(),
            bot_id: "coder".into(),
            conversation_id: "c1".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();
    assert!(matches!(
        turn2.check_write(&env.zone2.join("ok.txt")),
        AccessDecision::NeedsGrant { .. }
    ));

    // Resolve Always -> persists into sandbox_grants with granted_by = operator -> revocable.
    let p_host = turn2
        .record_pending(GrantKind::Host, "api.stripe.com", "billing api")
        .await
        .unwrap();
    let resolved_always = sbx
        .resolve_pending(&p_host.id, PendingDecision::Always)
        .await
        .unwrap();
    assert_eq!(resolved_always.status, PendingStatus::ApprovedAlways);

    let grants = sbx.list_grants(Some("coder")).await.unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].kind, GrantKind::Host);
    assert_eq!(grants[0].value, "api.stripe.com");
    assert_eq!(grants[0].granted_by, GrantSource::Operator);

    let turn3 = sbx
        .for_turn(TurnSandboxRequest {
            run_id: "r3".into(),
            bot_id: "coder".into(),
            conversation_id: "c1".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();
    assert!(turn3.check_host("api.stripe.com").is_allowed());

    assert!(
        sbx.remove_grant("coder", GrantKind::Host, "api.stripe.com")
            .await
            .unwrap()
    );
    assert!(sbx.list_grants(Some("coder")).await.unwrap().is_empty());

    // Expired pending requests are rejected with Conflict and marked expired without granting.
    let expired_pending = turn3
        .record_pending(GrantKind::Host, "expired.example.com", "needs access")
        .await
        .unwrap();
    sqlx::query("UPDATE sandbox_pending SET expires_at = '2020-01-01T00:00:00Z' WHERE id = ?1")
        .bind(&expired_pending.id)
        .execute(&pool)
        .await
        .unwrap();

    let err = sbx
        .resolve_pending(&expired_pending.id, PendingDecision::Always)
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::Conflict(_)),
        "expired pending must fail with Conflict, got {err:?}"
    );
    let status: String = sqlx::query_scalar("SELECT status FROM sandbox_pending WHERE id = ?1")
        .bind(&expired_pending.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "expired");
    assert!(sbx.list_grants(Some("coder")).await.unwrap().is_empty());
}
