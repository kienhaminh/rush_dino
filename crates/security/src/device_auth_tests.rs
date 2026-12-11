use ed25519_dalek::SigningKey;

use super::*;

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

const NOW: u64 = 1_765_000_000;

#[test]
fn a_device_signed_request_verifies_once_and_only_for_its_own_request() {
    let key = key(7);
    let id = "dev_0123456789abcdef0123";
    let header = device_authorization(&key, id, "POST", "/api/chat", b"{\"m\":1}", NOW, "n1");
    let nonces = NonceCache::new();
    let lookup = |wanted: &str| (wanted == id).then(|| key.verifying_key());

    assert_eq!(
        verify_device_request(
            &header,
            NOW + 5,
            "POST",
            "/api/chat",
            b"{\"m\":1}",
            lookup,
            &nonces
        ),
        Ok(id.to_owned())
    );
    assert_eq!(
        verify_device_request(
            &header,
            NOW + 5,
            "POST",
            "/api/chat",
            b"{\"m\":1}",
            lookup,
            &nonces
        ),
        Err(DeviceAuthError::ReplayedNonce)
    );
    let other_body = device_authorization(&key, id, "POST", "/api/chat", b"{\"m\":1}", NOW, "n2");
    assert_eq!(
        verify_device_request(
            &other_body,
            NOW,
            "POST",
            "/api/chat",
            b"{\"m\":2}",
            lookup,
            &nonces
        ),
        Err(DeviceAuthError::InvalidSignature)
    );
    let other_path = device_authorization(&key, id, "GET", "/api/config", b"", NOW, "n3");
    assert_eq!(
        verify_device_request(
            &other_path,
            NOW,
            "GET",
            "/api/devices",
            b"",
            lookup,
            &nonces
        ),
        Err(DeviceAuthError::InvalidSignature)
    );
}

#[test]
fn unknown_revoked_stale_or_foreign_keys_are_refused() {
    let id = "dev_0123456789abcdef0123";
    let nonces = NonceCache::new();
    let header = device_authorization(&key(1), id, "GET", "/api/config", b"", NOW, "n");
    assert_eq!(
        verify_device_request(&header, NOW, "GET", "/api/config", b"", |_| None, &nonces),
        Err(DeviceAuthError::UnknownDevice)
    );
    assert_eq!(
        verify_device_request(
            &header,
            NOW,
            "GET",
            "/api/config",
            b"",
            |_| Some(key(2).verifying_key()),
            &nonces
        ),
        Err(DeviceAuthError::InvalidSignature)
    );
    assert_eq!(
        verify_device_request(
            &header,
            NOW + MAX_CLOCK_SKEW_SECS + 1,
            "GET",
            "/api/config",
            b"",
            |_| Some(key(1).verifying_key()),
            &nonces
        ),
        Err(DeviceAuthError::TimestampExpired)
    );
    // A device id signed into another id's header does not verify.
    let renamed = header.replace(id, "dev_ffffffffffffffffffff");
    assert_eq!(
        verify_device_request(
            &renamed,
            NOW,
            "GET",
            "/api/config",
            b"",
            |_| Some(key(1).verifying_key()),
            &nonces
        ),
        Err(DeviceAuthError::InvalidSignature)
    );
}

#[test]
fn headers_parse_strictly() {
    assert!(is_device_header("RD-ED25519 dev_x.1.n.s"));
    assert!(!is_device_header("HMAC-SHA256 1.n.s"));
    assert!(!is_device_header("RD-ED25519x"));
    for bad in [
        "RD-ED25519 ",
        "RD-ED25519 dev_0123456789abcdef0123.1.n",
        "RD-ED25519 dev_short.1.n.sig",
        "RD-ED25519 dev_0123456789abcdef0123.later.n.sig",
        "RD-ED25519 dev_0123456789abcdef0123.1..sig",
    ] {
        assert_eq!(
            parse_device_header(bad),
            Err(DeviceAuthError::MalformedHeader),
            "{bad}"
        );
    }
}

#[test]
fn registration_proves_the_key_belongs_to_the_caller() {
    let key = key(9);
    let public = encode_public_key(&key.verifying_key());
    let proof = sign_registration(&key, "token-abcdefghijklmnopqrstu");
    assert!(verify_registration("token-abcdefghijklmnopqrstu", &public, &proof).is_ok());
    assert!(verify_registration("token-other-abcdefghijklmnop", &public, &proof).is_err());
    let other = encode_public_key(&self::key(10).verifying_key());
    assert!(verify_registration("token-abcdefghijklmnopqrstu", &other, &proof).is_err());
    assert!(decode_public_key("not-a-key").is_none());
    // The identity point is a weak key.
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert!(decode_public_key(&URL_SAFE_NO_PAD.encode(identity)).is_none());
}

#[test]
fn ids_tokens_and_names() {
    let id = new_device_id();
    assert!(is_device_id(&id), "{id}");
    let token = new_connect_token();
    assert_eq!(token.len(), 26);
    assert!(is_connect_token(&token));
    assert_ne!(token, new_connect_token());
    assert!(!is_connect_token("short"));
    assert!(!is_connect_token("has spaces in it which is bad"));
    assert_eq!(connect_token_hash(&token).len(), 64);
    assert_eq!(
        clean_device_name("  Kien's MacBook  ").as_deref(),
        Some("Kien's MacBook")
    );
    assert_eq!(clean_device_name("   "), None);
    assert_eq!(clean_device_name("bad\nname"), None);
    assert_eq!(clean_device_name(&"x".repeat(65)), None);
}

/// The desktop crate signs with its own copy of this scheme; this vector pins the format both use.
#[test]
fn signature_vector_shared_with_the_desktop_signer() {
    let header = device_authorization(
        &key(42),
        "dev_00112233445566778899",
        "GET",
        "/api/config",
        b"",
        1_700_000_000,
        "nonce",
    );
    assert_eq!(
        header,
        "RD-ED25519 dev_00112233445566778899.1700000000.nonce.gVoe9EmcsH64gPkhNFR-utpoKbK6RcgnQkfPSSEYFawJZIWFTzeD4ByQ_EN_i12U0QHYowhkocHj8H4DrNNcAA"
    );
}

/// The registration proof the desktop sends with a connect code; the desktop pins it too.
#[test]
fn registration_vector_shared_with_the_desktop() {
    let proof = sign_registration(&key(42), "abcdefghijklmnopqrstuvwxyz");
    assert_eq!(
        proof,
        "PyaemoLcWKCO7A1ab9xLcf_QRTmPQMGaTqMmPvloDPVLqJETSU8XONf4IBgUbOaYTML8zI5jUhDlkCWbxW0xCQ"
    );
    let public_key = encode_public_key(&key(42).verifying_key());
    assert!(verify_registration("abcdefghijklmnopqrstuvwxyz", &public_key, &proof).is_ok());
}

#[test]
fn the_precheck_refuses_unknown_devices_and_stale_times_before_any_body() {
    let key = key(9);
    let id = "dev_0123456789abcdef0999";
    let header = device_authorization(&key, id, "GET", "/api/config?x=1", b"", NOW, "p1");
    let live = |wanted: &str| (wanted == id).then(|| key.verifying_key());

    assert_eq!(
        precheck_device_request(&header, NOW, |_| None).map(|_| ()),
        Err(DeviceAuthError::UnknownDevice)
    );
    assert_eq!(
        precheck_device_request(&header, NOW + MAX_CLOCK_SKEW_SECS + 1, live).map(|_| ()),
        Err(DeviceAuthError::TimestampExpired)
    );
    assert_eq!(
        precheck_device_request("RD-ED25519 nonsense", NOW, live).map(|_| ()),
        Err(DeviceAuthError::MalformedHeader)
    );
    let nonces = NonceCache::new();
    let checked = precheck_device_request(&header, NOW, live).expect("precheck passes");
    assert_eq!(
        checked.verify("GET", "/api/config?x=1", b"", &nonces),
        Ok(id.to_owned())
    );
}

#[test]
fn the_query_string_is_part_of_what_a_device_signs() {
    let key = key(10);
    let id = "dev_0123456789abcdef0aaa";
    let header = device_authorization(&key, id, "GET", "/api/files?path=a", b"", NOW, "q1");
    let live = |wanted: &str| (wanted == id).then(|| key.verifying_key());
    assert_eq!(
        verify_device_request(
            &header,
            NOW,
            "GET",
            "/api/files?path=b",
            b"",
            live,
            &NonceCache::new()
        ),
        Err(DeviceAuthError::InvalidSignature)
    );
}
