use rcgen::PublicKeyData as _;

use super::*;

#[test]
fn a_certificate_pins_to_its_own_public_key() {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("key");
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
        .expect("params")
        .self_signed(&key)
        .expect("certificate");

    let pin = certificate_pin(cert.der()).expect("certificate parses");

    assert_eq!(pin, spki_pin(&key.subject_public_key_info()));
    assert!(is_pin(&pin), "{pin}");
    assert_eq!(pem_certificate_pin(cert.pem().as_bytes()), Some(pin));
    assert_eq!(pem_certificate_pin(b"no certificate here"), None);
}

#[test]
fn a_new_key_gives_another_pin_and_garbage_gives_none() {
    let make = || {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("key");
        let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
            .expect("params")
            .self_signed(&key)
            .expect("certificate");
        certificate_pin(cert.der()).expect("pin")
    };
    assert_ne!(make(), make());
    assert_eq!(certificate_pin(b"not a certificate"), None);
    assert!(!is_pin("short"));
    assert!(!is_pin(&"A".repeat(44)));
}

#[test]
fn the_pin_of_a_known_key_matches_the_desktop_vector() {
    // The desktop's tls tests pin the same SubjectPublicKeyInfo to the same value.
    let spki: Vec<u8> = (0u8..91).collect();
    assert_eq!(
        spki_pin(&spki),
        "WNKUWbITCi4VElLUCLlebaxCTFZAYuuRHMdkQMuSbKA"
    );
}
