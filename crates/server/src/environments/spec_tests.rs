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
        ("[data]\nstrategy = \"supabase-branch\"", "supabase-branch"),
        ("[data]\nstrategy = \"container\"", "container"),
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

#[test]
fn data_strategies_copy_sqlite_or_clone_a_postgres_template() {
    let base = "version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\n";
    assert_eq!(Spec::parse(base).unwrap().data, DataSpec::None);
    let sqlite = Spec::parse(&format!(
        "{base}[data]\nstrategy = \"sqlite-copy\"\nsource = \"data/dev.sqlite\"\nseed = \"sqlite3 \\\"$RUSHDINO_ENV_DATABASE_PATH\\\" < seed.sql\"\n"
    ))
    .unwrap();
    assert_eq!(
        sqlite.data,
        DataSpec::SqliteCopy {
            source: PathBuf::from("data/dev.sqlite")
        }
    );
    assert!(sqlite.seed.as_deref().unwrap().starts_with("sqlite3"));
    let postgres = Spec::parse(&format!(
        "{base}[data]\nstrategy = \"postgres-template\"\nsource = \"shop_seed\"\n"
    ))
    .unwrap();
    assert_eq!(
        postgres.data,
        DataSpec::PostgresTemplate {
            template: "shop_seed".into(),
            url_env: "DATABASE_URL".into()
        }
    );
    let renamed = Spec::parse(&format!(
        "{base}[data]\nstrategy = \"postgres-template\"\nsource = \"shop_seed\"\nurl_env = \"SHOP_DB_URL\"\n"
    ))
    .unwrap();
    assert_eq!(
        renamed.data,
        DataSpec::PostgresTemplate {
            template: "shop_seed".into(),
            url_env: "SHOP_DB_URL".into()
        }
    );
    let seeded = Spec::parse(&format!("{base}[data]\nseed = \"bun run seed\"\n")).unwrap();
    assert_eq!(seeded.data, DataSpec::None);
    assert_eq!(seeded.seed.as_deref(), Some("bun run seed"));
}

#[test]
fn data_sources_and_variables_are_validated() {
    let base = "version = 1\n[[services]]\nname=\"a\"\nrun=\"x\"\n[data]\n";
    for (data, word) in [
        ("strategy = \"sqlite-copy\"", "source"),
        (
            "strategy = \"sqlite-copy\"\nsource = \"/var/db.sqlite\"",
            "relative",
        ),
        (
            "strategy = \"sqlite-copy\"\nsource = \"../shared.sqlite\"",
            "relative",
        ),
        (
            "strategy = \"sqlite-copy\"\nsource = \"db.sqlite\"\nurl_env = \"X\"",
            "url_env",
        ),
        ("strategy = \"postgres-template\"", "source"),
        (
            "strategy = \"postgres-template\"\nsource = \"shop; DROP\"",
            "database name",
        ),
        (
            "strategy = \"postgres-template\"\nsource = \"s\"\nurl_env = \"PATH\"",
            "url_env",
        ),
        (
            "strategy = \"postgres-template\"\nsource = \"s\"\nurl_env = \"RUSHDINO_X\"",
            "url_env",
        ),
        (
            "strategy = \"postgres-template\"\nsource = \"s\"\nurl_env = \"lower\"",
            "url_env",
        ),
        ("strategy = \"redis\"", "strategy"),
        ("seed = \" \"", "seed"),
    ] {
        let message = refusal(&format!("{base}{data}"));
        assert!(message.contains(word), "{data}: {message}");
    }
}
