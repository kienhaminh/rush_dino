use axum::http::HeaderValue;

use super::*;

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs {
        map.append(
            axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_str(value).unwrap(),
        );
    }
    map
}

#[test]
fn an_edge_proxy_reports_the_client_in_x_real_ip_or_the_last_forwarded_entry() {
    assert_eq!(
        forwarded_client(&headers(&[
            ("x-real-ip", "198.51.100.4"),
            ("x-forwarded-for", "10.0.0.1"),
        ])),
        Some("198.51.100.4".parse().unwrap())
    );
    // The first entries are whatever the client sent; the proxy appends the address it saw.
    assert_eq!(
        forwarded_client(&headers(&[("x-forwarded-for", "1.2.3.4, 198.51.100.5")])),
        Some("198.51.100.5".parse().unwrap())
    );
    assert_eq!(
        forwarded_client(&headers(&[
            ("x-forwarded-for", "1.2.3.4"),
            ("x-forwarded-for", "198.51.100.6"),
        ])),
        Some("198.51.100.6".parse().unwrap())
    );
    assert_eq!(
        forwarded_client(&headers(&[("x-real-ip", "nonsense")])),
        None
    );
    // A proxy entry that is not an address never falls back to one the client wrote.
    assert_eq!(
        forwarded_client(&headers(&[("x-forwarded-for", "1.2.3.4, unknown")])),
        None
    );
    assert_eq!(forwarded_client(&HeaderMap::new()), None);
}

#[test]
fn the_public_address_comes_from_config_then_railway_then_this_computer() {
    let mut config = RemoteConfig {
        public_url: Some(" https://rushdino.example.com/ ".to_owned()),
        mode: RemoteMode::Edge,
        ..RemoteConfig::default()
    };
    assert_eq!(
        public_url(&config).as_deref(),
        Some("https://rushdino.example.com")
    );
    config.public_url = None;
    config.mode = RemoteMode::Off;
    assert_eq!(public_url(&config), None);
    config.mode = RemoteMode::Tls;
    if std::env::var_os("RAILWAY_PUBLIC_DOMAIN").is_none() {
        if let Some(url) = public_url(&config) {
            assert!(url.starts_with("https://"), "{url}");
            assert!(url.ends_with(":28843"), "{url}");
        }
    }
}

#[test]
fn bind_addresses_bracket_ipv6() {
    assert_eq!(bind_address("0.0.0.0", 28843), "0.0.0.0:28843");
    assert_eq!(bind_address("::", 443), "[::]:443");
}

#[test]
fn tls_makes_a_certificate_once_and_keeps_its_pin() {
    let home = tempfile::tempdir().unwrap();
    let config = RemoteConfig {
        mode: RemoteMode::Tls,
        public_url: Some("https://203.0.113.20:28843".to_owned()),
        ..RemoteConfig::default()
    };
    let first = Remote::prepare(&config, home.path()).expect("prepare");
    let pin = first.pin.clone().expect("a made certificate is pinned");
    assert!(rushdino_security::tls_pin::is_pin(&pin), "{pin}");
    assert!(first.tls.is_some());
    let pem = std::fs::read(home.path().join("tls/server-cert.pem")).unwrap();
    let leaf = {
        use rustls_pki_types::pem::PemObject as _;
        rustls_pki_types::CertificateDer::from_pem_slice(&pem).unwrap()
    };
    assert_eq!(
        rushdino_security::tls_pin::certificate_pin(&leaf).as_deref(),
        Some(pin.as_str())
    );

    let again = Remote::prepare(&config, home.path()).expect("prepare again");
    assert_eq!(again.pin.as_deref(), Some(pin.as_str()));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let key = home.path().join("tls/server-key.pem");
        let mode = std::fs::metadata(key).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir = std::fs::metadata(home.path().join("tls")).unwrap();
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn an_operators_own_certificate_is_not_pinned_and_half_a_pair_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let cert = rcgen::CertificateParams::new(vec!["rushdino.example.com".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let cert_path = home.path().join("chain.pem");
    let key_path = home.path().join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();

    let own = RemoteConfig {
        mode: RemoteMode::Tls,
        tls_cert: Some(cert_path.clone()),
        tls_key: Some(key_path),
        ..RemoteConfig::default()
    };
    let remote = Remote::prepare(&own, home.path()).expect("own certificate");
    assert_eq!(remote.pin, None);
    assert!(!home.path().join("tls").exists(), "nothing made");

    let half = RemoteConfig {
        tls_key: None,
        ..own
    };
    assert!(Remote::prepare(&half, home.path()).is_err());
}

#[test]
fn edge_and_off_need_no_certificate() {
    let home = tempfile::tempdir().unwrap();
    for mode in [RemoteMode::Edge, RemoteMode::Off] {
        let remote = Remote::prepare(
            &RemoteConfig {
                mode,
                ..RemoteConfig::default()
            },
            home.path(),
        )
        .unwrap();
        assert!(remote.tls.is_none() && remote.pin.is_none());
    }
    assert!(!home.path().join("tls").exists());
}
