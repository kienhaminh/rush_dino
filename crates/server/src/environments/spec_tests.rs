use super::*;

fn refusal(text: &str) -> String {
    match Spec::parse(text) {
        Ok(_) => panic!("expected a refusal for:\n{text}"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn minimal_spec_has_one_primary_service_on_an_automatic_port() {
    let spec = Spec::parse(
        r#"
        version = 1
        [[services]]
        name = "web"
        run = "python3 -m http.server $PORT"
        primary = true
        "#,
    )
    .expect("valid spec");
    assert!(spec.setup.is_empty());
    assert_eq!(spec.services.len(), 1);
    assert_eq!(spec.services[0].port, PortRequest::Auto);
    assert_eq!(spec.services[0].ready_timeout, Duration::from_secs(60));
    assert_eq!(spec.primary().name, "web");
}

#[test]
fn a_single_service_is_primary_without_saying_so() {
    let spec = Spec::parse(
        r#"
        version = 1
        [setup]
        run = ["true"]
        [[services]]
        name = "web"
        run = "serve"
        port = "fixed:3000"
        ready = { http = "/health", timeout_s = 5 }
        [access]
        proxy = "dedicated"
        "#,
    )
    .expect("valid spec");
    assert_eq!(spec.setup, vec!["true".to_owned()]);
    assert_eq!(spec.primary().port, PortRequest::Fixed(3000));
    assert_eq!(spec.primary().ready_http.as_deref(), Some("/health"));
    assert_eq!(spec.primary().ready_timeout, Duration::from_secs(5));
}

#[test]
fn unsupported_versions_and_unknown_tables_are_refused() {
    assert!(refusal("version = 2\n[[services]]\nname=\"a\"\nrun=\"x\"").contains("version"));
    assert!(
        refusal("version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\n[container]\nimage=\"x\"")
            .contains("container")
    );
    assert!(refusal("version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\nextra=1").contains("extra"));
}

#[test]
fn primary_service_must_be_unambiguous() {
    assert!(refusal("version = 1").contains("service"));
    let two = r#"
        version = 1
        [[services]]
        name = "a"
        run = "x"
        [[services]]
        name = "b"
        run = "y"
    "#;
    assert!(refusal(two).contains("primary"));
    let both = r#"
        version = 1
        [[services]]
        name = "a"
        run = "x"
        primary = true
        [[services]]
        name = "b"
        run = "y"
        primary = true
    "#;
    assert!(refusal(both).contains("primary"));
}

#[test]
fn service_names_and_ports_are_validated() {
    assert!(refusal("version = 1\n[[services]]\nname=\"Web App\"\nrun=\"x\"").contains("name"));
    assert!(refusal(
        "version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\nprimary=true\n[[services]]\nname=\"a\"\nrun=\"y\""
    )
    .contains("twice"));
    assert!(
        refusal("version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\nport=\"3000\"").contains("port")
    );
    assert!(refusal("version = 1\n[[services]]\nname=\"a\"\nrun=\"  \"").contains("run"));
}

#[test]
fn sections_not_built_yet_are_refused_instead_of_ignored() {
    let base = "version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\n";
    for (extra, word) in [
        ("[data]\nstrategy = \"sqlite-copy\"", "data"),
        ("[teardown]\nrun = [\"x\"]", "teardown"),
        ("[setup]\nrun = []\ncache_key = [\"bun.lock\"]", "cache_key"),
        (
            "[setup]\nrun = []\ncopy_from_source = [\".env\"]",
            "copy_from_source",
        ),
    ] {
        let message = refusal(&format!("{base}{extra}"));
        assert!(message.contains(word), "{extra}: {message}");
    }
    Spec::parse(&format!(
        "{base}[data]\nstrategy = \"none\"\n[access]\nproxy = \"auto\""
    ))
    .expect("none and auto are supported");
}

#[test]
fn access_proxy_is_auto_unless_declared() {
    let base = "version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\n";
    assert_eq!(Spec::parse(base).unwrap().proxy, ProxyRequest::Auto);
    for (mode, expected) in [
        ("shared", ProxyRequest::Shared),
        ("dedicated", ProxyRequest::Dedicated),
        ("auto", ProxyRequest::Auto),
    ] {
        let text = format!("{base}[access]\nproxy = \"{mode}\"\n");
        assert_eq!(Spec::parse(&text).unwrap().proxy, expected);
    }
    let wrong = Spec::parse(&format!("{base}[access]\nproxy = \"public\"\n")).unwrap_err();
    assert!(
        wrong.to_string().contains("auto, shared or dedicated"),
        "{wrong}"
    );
}
