//! Minimal AWS Signature Version 4 (SigV4) signer built on existing `ring` and `sha2` deps.

use chrono::{DateTime, Utc};
use ring::hmac;
use rushdino_common::{AppError, Result};
use sha2::{Digest, Sha256};
use url::Url;

pub const S3_SERVICE: &str = "s3";
pub const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
pub const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";
const MAX_PRESIGN_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct AwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SignedHeaders {
    pub amz_date: String,
    pub content_sha256: String,
    pub security_token: Option<String>,
    pub authorization: String,
}

/// RFC 3986 URI encoding used by AWS SigV4 (unreserved: `A-Z a-z 0-9 - _ . ~`).
pub fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved || (!encode_slash && byte == b'/') {
            out.push(byte as char);
        } else {
            out.push('%');
            let upper = b"0123456789ABCDEF";
            out.push(upper[(byte >> 4) as usize] as char);
            out.push(upper[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&k, data).as_ref().to_vec()
}

pub fn signing_key(secret: &str, date_stamp: &str, region: &str, service: &str) -> Vec<u8> {
    let k_secret = format!("AWS4{secret}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

fn host_header(url: &Url) -> Result<String> {
    let host = url
        .host_str()
        .ok_or_else(|| AppError::Validation("S3 URL has no host".into()))?;
    match url.port() {
        Some(port) => Ok(format!("{host}:{port}")),
        None => Ok(host.to_owned()),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn canonical_uri(url: &Url) -> String {
    let raw = url.path();
    if raw.is_empty() || raw == "/" {
        return "/".to_owned();
    }
    raw.split('/')
        .map(|seg| uri_encode(&percent_decode(seg), true))
        .collect::<Vec<_>>()
        .join("/")
}

fn canonical_query_string(pairs: &[(String, String)]) -> String {
    let mut encoded: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (uri_encode(k, true), uri_encode(v, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn existing_query_pairs(url: &Url) -> Vec<(String, String)> {
    url.query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn normalize_header_value(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn sign_headers(
    method: &str,
    url: &Url,
    region: &str,
    creds: &AwsCredentials,
    payload_sha256: &str,
    extra_headers: &[(&str, &str)],
    now: DateTime<Utc>,
) -> Result<SignedHeaders> {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let host = host_header(url)?;

    let mut headers: Vec<(String, String)> = vec![
        ("host".to_owned(), host),
        ("x-amz-content-sha256".to_owned(), payload_sha256.to_owned()),
        ("x-amz-date".to_owned(), amz_date.clone()),
    ];
    let security_token = creds
        .session_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(ref token) = security_token {
        headers.push(("x-amz-security-token".to_owned(), token.clone()));
    }
    for (name, value) in extra_headers {
        let lower = name.trim().to_ascii_lowercase();
        if !lower.is_empty() {
            headers.push((lower, normalize_header_value(value)));
        }
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let canonical_headers = headers
        .iter()
        .map(|(k, v)| format!("{k}:{v}\n"))
        .collect::<String>();
    let signed_headers = headers
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method.to_ascii_uppercase(),
        canonical_uri(url),
        canonical_query_string(&existing_query_pairs(url)),
        canonical_headers,
        signed_headers,
        payload_sha256
    );
    let credential_scope = format!("{date_stamp}/{region}/{S3_SERVICE}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_signing = signing_key(&creds.secret_access_key, &date_stamp, region, S3_SERVICE);
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        creds.access_key_id
    );

    Ok(SignedHeaders {
        amz_date,
        content_sha256: payload_sha256.to_owned(),
        security_token,
        authorization,
    })
}

pub fn presign_url(
    method: &str,
    url: &Url,
    region: &str,
    creds: &AwsCredentials,
    ttl_secs: u64,
    now: DateTime<Utc>,
) -> Result<Url> {
    let clamped_ttl = ttl_secs.clamp(1, MAX_PRESIGN_SECS);
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let host = host_header(url)?;
    let credential_scope = format!("{date_stamp}/{region}/{S3_SERVICE}/aws4_request");
    let credential = format!("{}/{credential_scope}", creds.access_key_id);

    let mut pairs = existing_query_pairs(url);
    pairs.push(("X-Amz-Algorithm".to_owned(), "AWS4-HMAC-SHA256".to_owned()));
    pairs.push(("X-Amz-Credential".to_owned(), credential));
    pairs.push(("X-Amz-Date".to_owned(), amz_date.clone()));
    pairs.push(("X-Amz-Expires".to_owned(), clamped_ttl.to_string()));
    pairs.push(("X-Amz-SignedHeaders".to_owned(), "host".to_owned()));
    if let Some(token) = creds
        .session_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        pairs.push(("X-Amz-Security-Token".to_owned(), token.to_owned()));
    }

    let canonical_qs = canonical_query_string(&pairs);
    let canonical_request = format!(
        "{}\n{}\n{}\nhost:{}\n\nhost\n{}",
        method.to_ascii_uppercase(),
        canonical_uri(url),
        canonical_qs,
        host,
        UNSIGNED_PAYLOAD
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_signing = signing_key(&creds.secret_access_key, &date_stamp, region, S3_SERVICE);
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let mut signed = url.clone();
    signed.set_query(Some(&format!("{canonical_qs}&X-Amz-Signature={signature}")));
    Ok(signed)
}
