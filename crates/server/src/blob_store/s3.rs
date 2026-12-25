//! S3-compatible `BlobStore` implementation (Railway Buckets, Cloudflare R2, AWS S3, GCS, MinIO).

use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chrono::Utc;
use reqwest::{header, Client, StatusCode};
use rushdino_common::{AppError, Result};
use url::Url;

use super::{
    guess_content_type, normalize_blob_key,
    sigv4::{self, AwsCredentials},
    BlobMeta, BlobStore, StoredBlob,
};

#[derive(Debug, Clone)]
pub struct S3Config {
    pub bucket: String,
    pub endpoint: Option<String>,
    pub region: String,
    pub prefix: String,
    pub path_style: bool,
    pub credentials: AwsCredentials,
}

pub struct S3BlobStore {
    client: Client,
    config: S3Config,
}

impl S3BlobStore {
    pub fn new(config: S3Config) -> Result<Self> {
        if config.bucket.trim().is_empty() {
            return Err(AppError::Validation("S3 bucket cannot be empty".into()));
        }
        if let Some(ref endpoint) = config.endpoint {
            let parsed = Url::parse(endpoint).map_err(|err| {
                AppError::Validation(format!("invalid S3 endpoint URL `{endpoint}`: {err}"))
            })?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(AppError::Validation(format!(
                    "S3 endpoint `{endpoint}` must be an http:// or https:// URL"
                )));
            }
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|err| AppError::Agent(format!("failed to build S3 HTTP client: {err}")))?;
        Ok(Self { client, config })
    }

    fn full_key(&self, normalized: &str) -> String {
        if self.config.prefix.is_empty() {
            normalized.to_owned()
        } else {
            format!("{}/{normalized}", self.config.prefix)
        }
    }

    pub(super) fn object_url(&self, key: &str) -> Result<(String, Url)> {
        let normalized = normalize_blob_key(key)?;
        let full_key = self.full_key(&normalized);
        let encoded_key = full_key
            .split('/')
            .map(|seg| sigv4::uri_encode(seg, true))
            .collect::<Vec<_>>()
            .join("/");
        let encoded_bucket = sigv4::uri_encode(&self.config.bucket, true);

        let url_str = if self.config.path_style {
            let base = match self.config.endpoint.as_deref() {
                Some(ep) => ep.trim_end_matches('/').to_owned(),
                None => format!("https://s3.{}.amazonaws.com", self.config.region),
            };
            format!("{base}/{encoded_bucket}/{encoded_key}")
        } else {
            match self.config.endpoint.as_deref() {
                Some(ep) => {
                    let mut parsed = Url::parse(ep).map_err(|err| {
                        AppError::Validation(format!("invalid S3 endpoint URL `{ep}`: {err}"))
                    })?;
                    let host = parsed
                        .host_str()
                        .ok_or_else(|| AppError::Validation("S3 endpoint has no host".into()))?;
                    let vhost = format!("{}.{host}", self.config.bucket);
                    parsed.set_host(Some(&vhost)).map_err(|err| {
                        AppError::Validation(format!("invalid S3 bucket host: {err}"))
                    })?;
                    let base = parsed.as_str().trim_end_matches('/');
                    format!("{base}/{encoded_key}")
                }
                None => format!(
                    "https://{}.s3.{}.amazonaws.com/{encoded_key}",
                    self.config.bucket, self.config.region
                ),
            }
        };

        let url = Url::parse(&url_str)
            .map_err(|err| AppError::Validation(format!("failed to construct S3 URL: {err}")))?;
        Ok((normalized, url))
    }

    fn apply_sigv4(
        &self,
        builder: reqwest::RequestBuilder,
        signed: &sigv4::SignedHeaders,
    ) -> reqwest::RequestBuilder {
        let mut req = builder
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.content_sha256)
            .header(header::AUTHORIZATION, &signed.authorization);
        if let Some(ref token) = signed.security_token {
            req = req.header("x-amz-security-token", token);
        }
        req
    }
}

async fn status_error(op: &str, response: reqwest::Response) -> AppError {
    let status = response.status();
    let snippet: String = response
        .text()
        .await
        .unwrap_or_default()
        .chars()
        .take(256)
        .collect();
    if snippet.trim().is_empty() {
        AppError::Agent(format!("S3 {op} failed ({status})"))
    } else {
        AppError::Agent(format!("S3 {op} failed ({status}): {}", snippet.trim()))
    }
}

#[async_trait]
impl BlobStore for S3BlobStore {
    fn backend_name(&self) -> &'static str {
        "s3"
    }

    fn is_remote(&self) -> bool {
        true
    }

    async fn put(&self, key: &str, bytes: Bytes, content_type: &str) -> Result<BlobMeta> {
        let (normalized, url) = self.object_url(key)?;
        let ct = if content_type.trim().is_empty() {
            guess_content_type(&normalized).to_owned()
        } else {
            content_type.trim().to_owned()
        };
        let payload_sha256 = sigv4::sha256_hex(&bytes);
        let size = bytes.len() as u64;
        let signed = sigv4::sign_headers(
            "PUT",
            &url,
            &self.config.region,
            &self.config.credentials,
            &payload_sha256,
            &[("content-type", &ct)],
            Utc::now(),
        )?;
        let response = self
            .apply_sigv4(
                self.client
                    .put(url)
                    .header(header::CONTENT_TYPE, &ct)
                    .body(bytes),
                &signed,
            )
            .send()
            .await
            .map_err(|err| AppError::Agent(format!("S3 PUT request failed: {err}")))?;
        if !response.status().is_success() {
            return Err(status_error("PUT", response).await);
        }
        Ok(BlobMeta {
            key: normalized,
            size,
            content_type: ct,
            sha256: payload_sha256,
        })
    }

    async fn get(&self, key: &str) -> Result<Option<StoredBlob>> {
        let (normalized, url) = self.object_url(key)?;
        let signed = sigv4::sign_headers(
            "GET",
            &url,
            &self.config.region,
            &self.config.credentials,
            sigv4::EMPTY_SHA256,
            &[],
            Utc::now(),
        )?;
        let response = self
            .apply_sigv4(self.client.get(url), &signed)
            .send()
            .await
            .map_err(|err| AppError::Agent(format!("S3 GET request failed: {err}")))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(status_error("GET", response).await);
        }
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| guess_content_type(&normalized).to_owned());
        let bytes = response
            .bytes()
            .await
            .map_err(|err| AppError::Agent(format!("S3 GET body failed: {err}")))?;
        Ok(Some(StoredBlob {
            bytes,
            content_type,
        }))
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let (_, url) = self.object_url(key)?;
        let signed = sigv4::sign_headers(
            "DELETE",
            &url,
            &self.config.region,
            &self.config.credentials,
            sigv4::EMPTY_SHA256,
            &[],
            Utc::now(),
        )?;
        let response = self
            .apply_sigv4(self.client.delete(url), &signed)
            .send()
            .await
            .map_err(|err| AppError::Agent(format!("S3 DELETE request failed: {err}")))?;
        if response.status() == StatusCode::NOT_FOUND || response.status().is_success() {
            return Ok(());
        }
        Err(status_error("DELETE", response).await)
    }

    async fn presign_get(&self, key: &str, ttl: Duration) -> Result<Option<String>> {
        let (_, url) = self.object_url(key)?;
        let signed = sigv4::presign_url(
            "GET",
            &url,
            &self.config.region,
            &self.config.credentials,
            ttl.as_secs().max(1),
            Utc::now(),
        )?;
        Ok(Some(signed.to_string()))
    }
}
