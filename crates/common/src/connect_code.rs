//! One-time connect codes: `rdc1-<base64url JSON>` carrying the server address, the pin of the
//! certificate it serves when the server made that certificate itself, and a token a desktop
//! trades for registering its device key. RushDino Desktop parses the same format with
//! its own copy (crates/desktop/src/client/connect_code.rs); the vector in the tests pins both.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};

pub const PREFIX: &str = "rdc1-";

/// What a connect code carries. `url` is missing when only the token is known (a Railway
/// `RUSHDINO_SETUP_CODE`), so the desktop asks for the address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectCode {
    #[serde(rename = "u", default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(rename = "t")]
    pub token: String,
    /// The SHA-256 of the server certificate's public key (base64url): the desktop connects to
    /// `url` only when the certificate it is served matches it, before it sends anything. Missing
    /// for a certificate a public CA signed (Railway, a domain of the operator's) or a tailnet.
    #[serde(rename = "f", default, skip_serializing_if = "Option::is_none")]
    pub cert_sha256: Option<String>,
}

impl ConnectCode {
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("connect code serializes");
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    /// An `rdc1-…` code, or a bare token.
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if let Some(body) = input.strip_prefix(PREFIX) {
            let json = URL_SAFE_NO_PAD.decode(body).ok()?;
            let code: Self = serde_json::from_slice(&json).ok()?;
            return (!code.token.is_empty()).then_some(code);
        }
        let bare = !input.is_empty()
            && input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        bare.then(|| Self {
            url: None,
            token: input.to_owned(),
            cert_sha256: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_bare_tokens_parse() {
        let code = ConnectCode {
            url: Some("https://rushdino.tail1234.ts.net".to_owned()),
            token: "abcdefghijklmnopqrstuvwxyz".to_owned(),
            cert_sha256: None,
        };
        let encoded = code.encode();
        assert_eq!(
            encoded,
            "rdc1-eyJ1IjoiaHR0cHM6Ly9ydXNoZGluby50YWlsMTIzNC50cy5uZXQiLCJ0IjoiYWJjZGVmZ2hpamtsbW5vcHFyc3R1dnd4eXoifQ"
        );
        assert_eq!(ConnectCode::parse(&format!("  {encoded}\n")), Some(code));
        assert_eq!(
            ConnectCode::parse("k3j4h5g6f7d8s9a0q1w2e3r4t5"),
            Some(ConnectCode {
                url: None,
                token: "k3j4h5g6f7d8s9a0q1w2e3r4t5".to_owned(),
                cert_sha256: None,
            })
        );
        assert_eq!(ConnectCode::parse("rdc1-not base64"), None);
        assert_eq!(ConnectCode::parse("two words"), None);
        assert_eq!(ConnectCode::parse(""), None);
    }

    #[test]
    fn a_pinned_code_carries_the_certificate_pin() {
        let code = ConnectCode {
            url: Some("https://203.0.113.7:28843".to_owned()),
            token: "abcdefghijklmnopqrstuvwxyz".to_owned(),
            cert_sha256: Some("WNKUWbITCi4VElLUCLlebaxCTFZAYuuRHMdkQMuSbKA".to_owned()),
        };
        let encoded = code.encode();
        assert_eq!(
            encoded,
            "rdc1-eyJ1IjoiaHR0cHM6Ly8yMDMuMC4xMTMuNzoyODg0MyIsInQiOiJhYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5eiIsImYiOiJXTktVV2JJVENpNFZFbExVQ0xsZWJheENURlpBWXV1UkhNZGtRTXVTYktBIn0"
        );
        assert_eq!(ConnectCode::parse(&encoded), Some(code));
    }
}
