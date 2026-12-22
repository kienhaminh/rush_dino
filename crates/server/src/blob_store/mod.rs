//! Media object storage (`BlobStore`): local filesystem by default, or any S3-compatible
//! object store (Railway Buckets, Cloudflare R2, AWS S3, GCS S3 interop, MinIO).

pub mod s3;
pub mod sigv4;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use bytes::Bytes;
use rushdino_common::{
    config::{StorageBackend, StorageConfig},
    AppError, Result,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobMeta {
    pub key: String,
    pub size: u64,
    pub content_type: String,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct StoredBlob {
    pub bytes: Bytes,
    pub content_type: String,
}

#[async_trait]
pub trait BlobStore: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn is_remote(&self) -> bool;
    async fn put(&self, key: &str, bytes: Bytes, content_type: &str) -> Result<BlobMeta>;
    async fn get(&self, key: &str) -> Result<Option<StoredBlob>>;
    async fn delete(&self, key: &str) -> Result<()>;
    async fn presign_get(&self, key: &str, ttl: Duration) -> Result<Option<String>>;
}

pub type SharedBlobStore = Arc<dyn BlobStore>;

/// Validates and normalizes a relative `/`-separated blob key.
pub fn normalize_blob_key(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("blob key cannot be empty".into()));
    }
    if trimmed.contains('\0') || trimmed.contains('\\') || trimmed.chars().any(char::is_control) {
        return Err(AppError::Validation(
            "blob key contains invalid characters".into(),
        ));
    }
    if trimmed.starts_with('/') || trimmed.ends_with('/') {
        return Err(AppError::Validation(
            "blob key must be a relative path without leading or trailing slashes".into(),
        ));
    }
    let mut parts = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(AppError::Validation(format!(
                "invalid blob key segment in `{raw}`"
            )));
        }
        parts.push(segment);
    }
    Ok(parts.join("/"))
}

pub fn guess_content_type(key_or_name: &str) -> &'static str {
    let ext = Path::new(key_or_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("pdf") => "application/pdf",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("m4a") => "audio/mp4",
        Some("ogg") => "audio/ogg",
        Some("txt") => "text/plain; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        Some("json") => "application/json",
        Some("csv") => "text/csv; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub struct LocalBlobStore {
    root: PathBuf,
}

impl LocalBlobStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn path_for(&self, key: &str) -> Result<(String, PathBuf)> {
        let normalized = normalize_blob_key(key)?;
        let mut path = self.root.clone();
        for segment in normalized.split('/') {
            path.push(segment);
        }
        Ok((normalized, path))
    }
}

#[async_trait]
impl BlobStore for LocalBlobStore {
    fn backend_name(&self) -> &'static str {
        "local"
    }

    fn is_remote(&self) -> bool {
        false
    }

    async fn put(&self, key: &str, bytes: Bytes, content_type: &str) -> Result<BlobMeta> {
        let (normalized, target) = self.path_for(key)?;
        let size = bytes.len() as u64;
        let sha256 = hex::encode(Sha256::digest(&bytes));
        let ct = if content_type.trim().is_empty() {
            guess_content_type(&normalized).to_owned()
        } else {
            content_type.trim().to_owned()
        };
        let data = bytes.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            use std::io::Write as _;
            let parent = target
                .parent()
                .ok_or_else(|| std::io::Error::other("blob path has no parent"))?;
            std::fs::create_dir_all(parent)?;
            let tmp_name = format!(".{}.tmp", uuid::Uuid::new_v4().simple());
            let tmp_path = parent.join(tmp_name);
            let mut file = std::fs::File::create(&tmp_path)?;
            if let Err(err) = file.write_all(&data).and_then(|()| file.sync_all()) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err);
            }
            drop(file);
            if let Err(err) = std::fs::rename(&tmp_path, &target) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err);
            }
            Ok(())
        })
        .await
        .map_err(|err| AppError::Agent(err.to_string()))??;
        Ok(BlobMeta {
            key: normalized,
            size,
            content_type: ct,
            sha256,
        })
    }

    async fn get(&self, key: &str) -> Result<Option<StoredBlob>> {
        let (normalized, target) = self.path_for(key)?;
        let result = tokio::fs::read(&target).await;
        match result {
            Ok(bytes) => Ok(Some(StoredBlob {
                bytes: Bytes::from(bytes),
                content_type: guess_content_type(&normalized).to_owned(),
            })),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let (_, target) = self.path_for(key)?;
        match tokio::fs::remove_file(&target).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    async fn presign_get(&self, key: &str, _ttl: Duration) -> Result<Option<String>> {
        let _ = normalize_blob_key(key)?;
        Ok(None)
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn non_empty_opt(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// Returns S3 credentials currently present in environment variables so the secret redactor
/// scrubs them from logs, traces, and outputs.
pub fn storage_env_secrets() -> Vec<String> {
    [
        "RUSHDINO_STORAGE__SECRET_ACCESS_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "RUSHDINO_STORAGE__SESSION_TOKEN",
        "AWS_SESSION_TOKEN",
    ]
    .into_iter()
    .filter_map(non_empty_env)
    .collect()
}

pub fn build_blob_store(config: &StorageConfig, home: &Path) -> Result<SharedBlobStore> {
    match config.backend {
        StorageBackend::Local => Ok(Arc::new(LocalBlobStore::new(home.join("blobs")))),
        StorageBackend::S3 => {
            let bucket = non_empty_opt(config.bucket.as_deref())
                .or_else(|| non_empty_env("AWS_S3_BUCKET_NAME"))
                .ok_or_else(|| {
                    AppError::Validation(
                        "storage.backend is `s3` but no bucket is configured (set RUSHDINO_STORAGE__BUCKET or AWS_S3_BUCKET_NAME)"
                            .into(),
                    )
                })?;
            let endpoint = non_empty_opt(config.endpoint.as_deref())
                .or_else(|| non_empty_env("AWS_ENDPOINT_URL_S3"))
                .or_else(|| non_empty_env("S3_ENDPOINT_URL"));
            let configured_region = config.region.trim();
            let region = if !configured_region.is_empty() && configured_region != "auto" {
                configured_region.to_owned()
            } else {
                non_empty_env("AWS_REGION")
                    .or_else(|| non_empty_env("AWS_DEFAULT_REGION"))
                    .unwrap_or_else(|| "auto".to_owned())
            };
            let access_key_id = non_empty_env("RUSHDINO_STORAGE__ACCESS_KEY_ID")
                .or_else(|| non_empty_env("AWS_ACCESS_KEY_ID"))
                .ok_or_else(|| {
                    AppError::Validation(
                        "storage.backend is `s3` but no access key is set (set RUSHDINO_STORAGE__ACCESS_KEY_ID or AWS_ACCESS_KEY_ID)"
                            .into(),
                    )
                })?;
            let secret_access_key = non_empty_env("RUSHDINO_STORAGE__SECRET_ACCESS_KEY")
                .or_else(|| non_empty_env("AWS_SECRET_ACCESS_KEY"))
                .ok_or_else(|| {
                    AppError::Validation(
                        "storage.backend is `s3` but no secret key is set (set RUSHDINO_STORAGE__SECRET_ACCESS_KEY or AWS_SECRET_ACCESS_KEY)"
                            .into(),
                    )
                })?;
            let session_token = non_empty_env("RUSHDINO_STORAGE__SESSION_TOKEN")
                .or_else(|| non_empty_env("AWS_SESSION_TOKEN"));
            let path_style = config.path_style.unwrap_or(endpoint.is_some());
            let prefix = config.prefix.trim().trim_matches('/').to_owned();
            if !prefix.is_empty() {
                let _ = normalize_blob_key(&prefix)?;
            }
            let endpoint_host = endpoint
                .as_deref()
                .and_then(|raw| url::Url::parse(raw).ok())
                .and_then(|url| url.host_str().map(str::to_owned));
            tracing::info!(
                backend = "s3",
                %bucket,
                %region,
                %prefix,
                path_style,
                endpoint_host = endpoint_host.as_deref().unwrap_or("amazonaws.com"),
                "media blob store configured"
            );
            let s3_config = s3::S3Config {
                bucket,
                endpoint,
                region,
                prefix,
                path_style,
                credentials: sigv4::AwsCredentials {
                    access_key_id,
                    secret_access_key,
                    session_token,
                },
            };
            Ok(Arc::new(s3::S3BlobStore::new(s3_config)?))
        }
    }
}

#[cfg(test)]
mod tests;
