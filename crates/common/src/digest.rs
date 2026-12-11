use sha2::{Digest, Sha256};

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Lowercase hex SHA-256 over null-byte-separated string parts (prevents concatenation collisions).
pub fn sha256_null_delimited(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hex::encode(hash.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_delimited_hash_prevents_boundary_collisions() {
        assert_ne!(
            sha256_null_delimited(&["ab", "c"]),
            sha256_null_delimited(&["a", "bc"])
        );
        let expected = sha256_hex(b"openai\0tok\0https://example.com\0");
        assert_eq!(
            sha256_null_delimited(&["openai", "tok", "https://example.com"]),
            expected
        );
    }
}
