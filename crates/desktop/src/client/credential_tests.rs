use ed25519_dalek::{Signature, SigningKey, Verifier as _};

use super::*;

fn pinned_key() -> SigningKey {
    SigningKey::from_bytes(&[42u8; 32])
}

#[test]
fn device_signature_matches_the_server_vector() {
    // Same vector as crates/security/src/device_auth_tests.rs.
    assert_eq!(
        device_authorization(
            &pinned_key(),
            "dev_00112233445566778899",
            "GET",
            "/api/config",
            b"",
            1_700_000_000,
            "nonce",
        ),
        "RD-ED25519 dev_00112233445566778899.1700000000.nonce.gVoe9EmcsH64gPkhNFR-utpoKbK6RcgnQkfPSSEYFawJZIWFTzeD4ByQ_EN_i12U0QHYowhkocHj8H4DrNNcAA"
    );
}

#[test]
fn registration_signature_matches_the_server_vector() {
    // Same vector as crates/security/src/device_auth_tests.rs.
    let key = pinned_key();
    let signature = registration_signature(&key, "abcdefghijklmnopqrstuvwxyz");
    assert_eq!(signature, REGISTRATION_VECTOR);
    let bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(&signature)
        .unwrap()
        .try_into()
        .unwrap();
    let message = format!(
        "rushdino-device-register-v1:abcdefghijklmnopqrstuvwxyz:{}",
        public_key_text(&key)
    );
    key.verifying_key()
        .verify(message.as_bytes(), &Signature::from_bytes(&bytes))
        .unwrap();
}

const REGISTRATION_VECTOR: &str =
    "PyaemoLcWKCO7A1ab9xLcf_QRTmPQMGaTqMmPvloDPVLqJETSU8XONf4IBgUbOaYTML8zI5jUhDlkCWbxW0xCQ";

#[test]
fn stored_credentials_round_trip() {
    let device = Credential::Device {
        device_id: "dev_00112233445566778899".to_owned(),
        key: Box::new(pinned_key()),
    };
    let stored = device.to_stored();
    assert!(stored.starts_with("ed25519:dev_00112233445566778899:"));
    assert_eq!(Credential::from_stored(&stored).unwrap(), device);

    let operator = Credential::from_stored(" 00ff10 ").unwrap();
    assert_eq!(operator, Credential::Operator(vec![0x00, 0xff, 0x10]));
    assert_eq!(operator.to_stored(), "00ff10");
    assert!(!operator.is_device() && device.is_device());

    for broken in [
        "ed25519:",
        "ed25519:dev_1:abcd",
        "ed25519::00",
        "not hex",
        "",
    ] {
        assert!(Credential::from_stored(broken).is_err(), "{broken}");
    }
}

#[test]
fn debug_output_hides_secrets() {
    let device = Credential::Device {
        device_id: "dev_00112233445566778899".to_owned(),
        key: Box::new(pinned_key()),
    };
    let text = format!("{device:?} {:?}", Credential::Operator(vec![0xab; 4]));
    assert!(text.contains("dev_00112233445566778899"));
    assert!(!text.contains(&hex::encode([42u8; 32])));
    assert!(!text.contains("abababab"));
}

#[test]
fn device_requests_sign_with_fresh_nonces() {
    let device = Credential::Device {
        device_id: "dev_00112233445566778899".to_owned(),
        key: Box::new(new_device_key()),
    };
    let a = device.authorization("GET", "/api/config", b"");
    let b = device.authorization("GET", "/api/config", b"");
    assert!(a.starts_with("RD-ED25519 dev_00112233445566778899."));
    assert_ne!(a, b);
}
