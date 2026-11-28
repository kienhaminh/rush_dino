use super::*;

/// Full YAML fixture covering all policy sections.
const FULL_YAML: &str = r#"
version: "1"
sandbox:
  filesystem:
    default: deny
    allow:
      - path: "~/documents"
        mode: read-write
    deny:
      - "~/.ssh"
  process:
    allow_privileged: false
    max_concurrent: 5
    deny_commands:
      - "sudo"
  network:
    default: deny
    on_block: prompt
    allow:
      - host: "api.openai.com"
        port: 443
        methods: [GET, POST]
        paths:
          - "/v1/chat/completions"
  inference:
    enabled: true
    route_via: "inference.local"
    strip_agent_credentials: true
    inject_provider: "local-inference"
providers:
  - name: "openai"
    inject:
      OPENAI_API_KEY: "${secret:openai_api_key}"
"#;

#[test]
fn full_yaml_parses_correctly() {
    let policy: SandboxPolicy =
        serde_yaml::from_str(FULL_YAML).expect("YAML should parse without error");

    assert_eq!(policy.version, "1");

    // Filesystem
    let fs = &policy.sandbox.filesystem;
    assert_eq!(fs.default, DefaultAction::Deny);
    assert_eq!(fs.allow.len(), 1);
    assert_eq!(fs.allow[0].mode, AccessMode::ReadWrite);
    assert_eq!(fs.deny.len(), 1);

    // Process
    let proc = &policy.sandbox.process;
    assert!(!proc.allow_privileged);
    assert_eq!(proc.max_concurrent, 5);
    assert_eq!(proc.deny_commands, vec!["sudo"]);

    // Network
    let net = &policy.sandbox.network;
    assert_eq!(net.default, DefaultAction::Deny);
    assert_eq!(net.on_block, BlockBehavior::Prompt);
    assert_eq!(net.allow.len(), 1);
    let rule = &net.allow[0];
    assert_eq!(rule.host, "api.openai.com");
    assert_eq!(rule.port, 443);
    assert_eq!(rule.methods, vec!["GET", "POST"]);
    assert_eq!(rule.paths, vec!["/v1/chat/completions"]);

    // Inference
    let inf = &policy.sandbox.inference;
    assert!(inf.enabled);
    assert_eq!(inf.route_via, "inference.local");
    assert!(inf.strip_agent_credentials);
    assert_eq!(inf.inject_provider, "local-inference");

    // Providers
    assert_eq!(policy.providers.len(), 1);
    let prov = &policy.providers[0];
    assert_eq!(prov.name, "openai");
    assert_eq!(
        prov.inject.get("OPENAI_API_KEY").map(String::as_str),
        Some("${secret:openai_api_key}")
    );
}

#[test]
fn tilde_is_expanded_in_filesystem_paths() {
    let home = dirs::home_dir()
        .expect("test account home")
        .to_string_lossy()
        .into_owned();

    let mut policy: SandboxPolicy = serde_yaml::from_str(FULL_YAML).expect("YAML should parse");

    expand_tilde_in_policy(&mut policy).expect("tilde expansion should use the platform home");

    let allow_path = policy.sandbox.filesystem.allow[0].path.to_string_lossy();
    assert!(
        allow_path.starts_with(&home),
        "allow path '{allow_path}' should start with home dir '{home}'"
    );
    assert!(
        !allow_path.starts_with('~'),
        "allow path should not contain literal ~"
    );

    let deny_path = policy.sandbox.filesystem.deny[0].to_string_lossy();
    assert!(
        deny_path.starts_with(&home),
        "deny path '{deny_path}' should start with home dir '{home}'"
    );
    assert!(
        !deny_path.starts_with('~'),
        "deny path should not contain literal ~"
    );
}
