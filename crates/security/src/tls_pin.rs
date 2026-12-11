//! The pin a desktop keeps for a server that serves its own certificate: the SHA-256 of the
//! certificate's public key (its SubjectPublicKeyInfo), base64url without padding. A connect code
//! carries it, so the desktop checks the server before it sends the code's token, and a server
//! that later answers with another key is refused. RushDino Desktop computes the same value in
//! crates/desktop/src/client/tls.rs; the tests pin both to the same vector.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rustls_pki_types::CertificateDer;
use sha2::{Digest, Sha256};

/// The pin of a DER certificate; `None` when it does not parse as an X.509 certificate.
pub fn certificate_pin(cert_der: &[u8]) -> Option<String> {
    let der = CertificateDer::from(cert_der);
    let cert = webpki::EndEntityCert::try_from(&der).ok()?;
    Some(spki_pin(cert.subject_public_key_info().as_ref()))
}

/// The pin of the first certificate in a PEM file's text (the server's own, before any chain).
pub fn pem_certificate_pin(pem: &[u8]) -> Option<String> {
    use rustls_pki_types::pem::PemObject as _;
    let leaf = CertificateDer::pem_slice_iter(pem).next()?.ok()?;
    certificate_pin(&leaf)
}

/// The pin of a DER SubjectPublicKeyInfo.
pub fn spki_pin(spki_der: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(spki_der))
}

/// Whether `value` has the shape of a pin: 43 base64url characters (32 bytes).
pub fn is_pin(value: &str) -> bool {
    value.len() == 43
        && URL_SAFE_NO_PAD
            .decode(value)
            .is_ok_and(|bytes| bytes.len() == 32)
}

#[cfg(test)]
#[path = "tls_pin_tests.rs"]
mod tests;
