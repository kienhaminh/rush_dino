//! Process-wide TLS setup and shared HTTP client builders.
//!
//! Installs `aws-lc-rs` (with post-quantum X25519MLKEM768 support) as the default rustls crypto
//! provider before any `reqwest` client is built, and keeps loopback HTTP requests free of
//! proxies and redirects.

use std::sync::OnceLock;

/// Installs `aws-lc-rs` (with post-quantum X25519MLKEM768 support) as the process-wide default
/// rustls crypto provider. Safe to call multiple times.
pub fn init_crypto() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// A client builder for requests to `base_url`.
pub fn client_builder(base_url: &str) -> reqwest::ClientBuilder {
    init_crypto();
    let mut builder = reqwest::Client::builder();
    if is_loopback_http(base_url) {
        builder = builder
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
    }
    builder
}

fn is_loopback_http(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).is_ok_and(|url| {
        url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "::1"))
    })
}

/// A shared client for short requests to `base_url` (health checks).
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
    PLAIN
        .get_or_init(|| {
            reqwest::Client::builder()
                .build()
                .expect("failed to build the shared HTTP client")
        })
        .clone()
}

/// An error with every cause it carries.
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
