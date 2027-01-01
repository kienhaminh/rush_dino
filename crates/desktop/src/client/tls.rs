//! Servers that serve a certificate they made themselves (a VPS without a domain): the connect
//! code carries the pin of that certificate, the SHA-256 of its public key (base64url, as
//! `crates/security/src/tls_pin.rs` computes it), and this desktop talks to the server's address
//! only over a TLS connection whose certificate has that key. The check runs in the handshake,
//! before any request (and so before a connect code's token) is sent. A server that answers with
//! another key is refused: there is no way to go on anyway; a new connect code brings a new pin.
//!
//! Every HTTP and WebSocket client for a server is made here, so a pinned address is never
//! reached without its pin. Addresses without a pin use the usual certificate checks.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock, RwLock};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, OtherError, SignatureScheme};
use sha2::{Digest, Sha256};

/// Part of the error text of a refused certificate; [`is_certificate_changed`] looks for it.
const CHANGED: &str = "certificate changed";

/// Pins by origin (`https://host:port`).
static PINS: LazyLock<RwLock<HashMap<String, String>>> = LazyLock::new(Default::default);

/// The pin of a DER SubjectPublicKeyInfo.
pub fn spki_pin(spki_der: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(spki_der))
}

/// The pin of a DER certificate; `None` when it does not parse.
pub fn certificate_pin(cert_der: &[u8]) -> Option<String> {
    let der = CertificateDer::from(cert_der);
    let cert = webpki::EndEntityCert::try_from(&der).ok()?;
    Some(spki_pin(cert.subject_public_key_info().as_ref()))
}

/// Whether `value` has the shape of a pin: 43 base64url characters (32 bytes).
pub fn is_pin(value: &str) -> bool {
    value.len() == 43
        && URL_SAFE_NO_PAD
            .decode(value)
            .is_ok_and(|bytes| bytes.len() == 32)
}

/// `https://host:port` of an `https` (or `wss`) URL, the port always written out; `None`
/// otherwise.
fn origin(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "https" | "wss") {
        return None;
    }
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    Some(format!("https://{}:{port}", host.to_ascii_lowercase()))
}

/// Pins `base_url` to `pin`, or with `None` takes its pin away. Only `https` addresses are
/// pinned.
pub fn remember(base_url: &str, pin: Option<&str>) {
    let Some(origin) = origin(base_url) else {
        return;
    };
    let mut pins = PINS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match pin.filter(|pin| is_pin(pin)) {
        Some(pin) => {
            pins.insert(origin, pin.to_owned());
        }
        None => {
            pins.remove(&origin);
        }
    }
}

/// The pin `base_url` is held to, if any.
pub fn pin_for(base_url: &str) -> Option<String> {
    let origin = origin(base_url)?;
    PINS.read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&origin)
        .cloned()
}

/// Installs `aws-lc-rs` (with post-quantum X25519MLKEM768 support) as the process-wide default
/// rustls crypto provider so `reqwest`, `tokio-tungstenite`, and pinned TLS clients share one
/// provider. Safe to call multiple times.
pub fn init_crypto() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// A client builder for requests to `base_url`: held to its pin when it has one.
pub fn client_builder(base_url: &str) -> reqwest::ClientBuilder {
    init_crypto();
    let mut builder = reqwest::Client::builder();
    if is_loopback_http(base_url) {
        builder = builder
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
    }
    match pin_for(base_url) {
        Some(pin) => builder.use_preconfigured_tls(pinned_config(&pin)),
        None => builder,
    }
}

fn is_loopback_http(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).is_ok_and(|url| {
        url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "::1"))
    })
}

/// A shared client for short requests to `base_url` (health checks, pairing): one per pin.
pub fn client_for(base_url: &str) -> reqwest::Client {
    init_crypto();
    static LOCAL: OnceLock<reqwest::Client> = OnceLock::new();
    if is_loopback_http(base_url) {
        return LOCAL
            .get_or_init(|| {
                client_builder(base_url)
                    .build()
                    .expect("failed to build local HTTP client")
            })
            .clone();
    }
    static PLAIN: OnceLock<reqwest::Client> = OnceLock::new();
    static PINNED: LazyLock<RwLock<HashMap<String, reqwest::Client>>> =
        LazyLock::new(Default::default);
    let Some(pin) = pin_for(base_url) else {
        return PLAIN
            .get_or_init(|| {
                reqwest::Client::builder()
                    .build()
                    .expect("failed to build the shared HTTP client")
            })
            .clone();
    };
    if let Some(client) = PINNED
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&pin)
    {
        return client.clone();
    }
    let client = client_builder(base_url)
        .build()
        .expect("failed to build a pinned HTTP client");
    PINNED
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(pin, client.clone());
    client
}

/// The TLS connector for a WebSocket to `url` (`wss://…`) when its address is pinned; `None`
/// uses the usual certificate checks.
pub fn websocket_connector(url: &str) -> Option<tokio_tungstenite::Connector> {
    pin_for(url).map(|pin| tokio_tungstenite::Connector::Rustls(Arc::new(pinned_config(&pin))))
}

fn pinned_config(pin: &str) -> rustls::ClientConfig {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let algorithms = provider.signature_verification_algorithms;
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs supports the default TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier {
            pin: pin.to_owned(),
            algorithms,
        }))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

/// Accepts exactly the certificate whose public key has the pin. Its name and dates do not
/// matter: the pin came from the server's own computer in the connect code, and the handshake
/// still proves the server holds the private key.
#[derive(Debug)]
struct PinnedVerifier {
    pin: String,
    algorithms: WebPkiSupportedAlgorithms,
}

struct CertificateChanged;

/// rustls shows this error with `Debug`, so that is where the words a person reads go.
impl std::fmt::Debug for CertificateChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl std::fmt::Display for CertificateChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{CHANGED}: the server's certificate does not match the one in the connect code"
        )
    }
}

impl std::error::Error for CertificateChanged {}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if certificate_pin(end_entity).as_deref() == Some(self.pin.as_str()) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(CertificateError::Other(
                OtherError(Arc::new(CertificateChanged)),
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// An error with every cause it carries, so a refused certificate deep in a request error shows.
pub fn error_text(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

/// Whether an error text says a pinned server answered with another certificate.
pub fn is_certificate_changed(error_text: &str) -> bool {
    error_text.contains(CHANGED)
}

#[cfg(test)]
#[path = "tls_tests.rs"]
mod tests;
