use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rustls::pki_types::pem::PemObject as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

/// A throwaway self-signed certificate (P-256, `localhost` and 127.0.0.1) for these tests only.
const CERT: &str = "-----BEGIN CERTIFICATE-----
MIIBozCCAUmgAwIBAgIUGpKdDxmcNwitTfIzOLQKJT9eNIYwCgYIKoZIzj0EAwIw
GDEWMBQGA1UEAwwNUnVzaERpbm8gdGVzdDAgFw0yNjEyMTExMzUzNTBaGA8yMTI2
MTExNzEzNTM1MFowGDEWMBQGA1UEAwwNUnVzaERpbm8gdGVzdDBZMBMGByqGSM49
AgEGCCqGSM49AwEHA0IABGXenFsPBdfxOPsgdpjVG3+IQeaJTeekCq5iwKWwOpzo
xHv/CwzieqkVg39nJkZAvWoyiLKJd48Tf8OV+3HZ1PujbzBtMB0GA1UdDgQWBBSa
xsemSWjmyJeJfgPvzyOznmTfVzAfBgNVHSMEGDAWgBSaxsemSWjmyJeJfgPvzyOz
nmTfVzAPBgNVHRMBAf8EBTADAQH/MBoGA1UdEQQTMBGCCWxvY2FsaG9zdIcEfwAA
ATAKBggqhkjOPQQDAgNIADBFAiEApcSxh7KY3210qvv2QajebcdMqxEIXooWdb+j
d7dNYJYCIHrlgewlWNKFA7ResVOei4AbDzyNvYxKZOLcA9AXmZij
-----END CERTIFICATE-----";
const KEY: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgAoyavFUGAc0QEK5h
Ekyqoa8UJ5uftApBnrrzdKOBvH2hRANCAARl3pxbDwXX8Tj7IHaY1Rt/iEHmiU3n
pAquYsClsDqc6MR7/wsM4nqpFYN/ZyZGQL1qMoiyiXePE3/Dlftx2dT7
-----END PRIVATE KEY-----";
/// The pin of [`CERT`], computed with openssl:
/// `openssl x509 -pubkey -noout | openssl pkey -pubin -outform der | openssl dgst -sha256`.
const CERT_PIN: &str = "Yq9HFi8EbCfbGtNoXq8LlTSM9jxMMJUv9kuK8i-5b78";

#[test]
fn the_pin_of_a_known_key_matches_the_server_vector() {
    // crates/security/src/tls_pin_tests.rs pins the same SubjectPublicKeyInfo to the same value.
    let spki: Vec<u8> = (0u8..91).collect();
    assert_eq!(
        spki_pin(&spki),
        "WNKUWbITCi4VElLUCLlebaxCTFZAYuuRHMdkQMuSbKA"
    );
    let cert = CertificateDer::from_pem_slice(CERT.as_bytes()).unwrap();
    assert_eq!(certificate_pin(&cert).as_deref(), Some(CERT_PIN));
    assert!(is_pin(CERT_PIN));
    assert!(!is_pin("short"));
    assert_eq!(certificate_pin(b"garbage"), None);
}

#[test]
fn pins_are_kept_per_https_origin() {
    remember("https://Pins.Example.com:28843/", Some(CERT_PIN));
    assert_eq!(
        pin_for("https://pins.example.com:28843").as_deref(),
        Some(CERT_PIN)
    );
    // Another port, plain http or a malformed pin is not pinned.
    assert_eq!(pin_for("https://pins.example.com"), None);
    remember("http://plain.example.com:28843", Some(CERT_PIN));
    assert_eq!(pin_for("http://plain.example.com:28843"), None);
    remember("https://bad.example.com", Some("not-a-pin"));
    assert_eq!(pin_for("https://bad.example.com"), None);
    remember("https://pins.example.com:28843", None);
    assert_eq!(pin_for("https://pins.example.com:28843"), None);
}

/// A TLS server with [`CERT`] that answers every request `200 {}`; counts the requests it read.
async fn serve() -> (String, Arc<AtomicUsize>) {
    let certs = vec![CertificateDer::from_pem_slice(CERT.as_bytes()).unwrap()];
    let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let counted = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            let counted = counted.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut buffer = [0u8; 4096];
                if tls.read(&mut buffer).await.unwrap_or(0) == 0 {
                    return;
                }
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = tls
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
                    )
                    .await;
                let _ = tls.shutdown().await;
            });
        }
    });
    (format!("https://127.0.0.1:{}", addr.port()), requests)
}

#[tokio::test]
async fn a_pinned_server_is_reached_only_with_its_certificate() {
    let (base, requests) = serve().await;

    // Without a pin the self-signed certificate is refused by the usual checks.
    assert!(
        client_for(&base)
            .get(format!("{base}/healthz"))
            .send()
            .await
            .is_err()
    );

    remember(&base, Some(CERT_PIN));
    let response = client_for(&base)
        .get(format!("{base}/healthz"))
        .send()
        .await
        .expect("the pinned certificate is accepted");
    assert!(response.status().is_success());
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    // Another pin: refused in the handshake, before the request is sent.
    remember(&base, Some("WNKUWbITCi4VElLUCLlebaxCTFZAYuuRHMdkQMuSbKA"));
    let error = client_for(&base)
        .get(format!("{base}/healthz"))
        .send()
        .await
        .expect_err("another certificate is refused");
    let text = error_text(&error);
    assert!(is_certificate_changed(&text), "{text}");
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    remember(&base, None);
}
