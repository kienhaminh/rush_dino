//! Fingerprint the exact reconstructed child context without reading credential contents.
use super::PilotApiError;
use axum::http::StatusCode;
use rushdino_common::{orchestration::FakeProbeConfig, PilotConnectionProfile};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
#[derive(Clone)]
pub(super) struct ConnectionContext {
    pub fingerprint: String,
    pub installed: bool,
    pub supported: bool,
}
pub(super) async fn inspect(
    profile: &PilotConnectionProfile,
) -> Result<ConnectionContext, PilotApiError> {
    let p = profile.clone();
    tokio::task::spawn_blocking(move || inspect_sync(&p))
        .await
        .map_err(|_| error())?
}
fn error() -> PilotApiError {
    PilotApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "connection_context_unavailable",
        "Cannot establish the configured child context.",
    )
}
fn inspect_sync(profile: &PilotConnectionProfile) -> Result<ConnectionContext, PilotApiError> {
    let mut h = Sha256::new();
    h.update(b"rushdino:child-context:v1\0");
    h.update(serde_json::to_vec(profile).map_err(|_| error())?);
    match profile {
        PilotConnectionProfile::Fake {
            probe: Some(cfg), ..
        } => {
            let installed = cfg.executable.is_file();
            if installed {
                path_identity(&mut h, &cfg.executable)?;
                let meta = std::fs::metadata(&cfg.executable).map_err(|_| error())?;
                if meta.len() > 16 * 1024 * 1024 {
                    return Err(error());
                }
                let mut bytes = Vec::new();
                std::fs::File::open(&cfg.executable)
                    .map_err(|_| error())?
                    .take(16 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| error())?;
                if bytes.len() > 16 * 1024 * 1024 {
                    return Err(error());
                }
                h.update(bytes);
            }
            h.update(
                std::fs::canonicalize(&cfg.home)
                    .map_err(|_| error())?
                    .to_string_lossy()
                    .as_bytes(),
            );
            permission_identity(&mut h, &std::fs::metadata(&cfg.home).map_err(|_| error())?);
            for path in &cfg.path {
                path_identity(&mut h, path)?;
            }
            let mut entries = walkdir::WalkDir::new(&cfg.config_dir)
                .follow_links(false)
                .into_iter()
                .take(257)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| error())?;
            if entries.len() > 256 {
                return Err(error());
            }
            entries.sort_by(|a, b| a.path().cmp(b.path()));
            for entry in entries {
                if entry.file_type().is_symlink() {
                    return Err(error());
                }
                path_identity(&mut h, entry.path())?;
            }
            Ok(ConnectionContext {
                fingerprint: hex::encode(h.finalize()),
                installed,
                supported: cfg.version == "1",
            })
        }
        PilotConnectionProfile::NativeCli { executable, .. } => Ok(ConnectionContext {
            fingerprint: hex::encode(h.finalize()),
            installed: executable.is_file(),
            supported: false,
        }),
        PilotConnectionProfile::Api { .. } => Ok(ConnectionContext {
            fingerprint: hex::encode(h.finalize()),
            installed: true,
            supported: false,
        }),
        PilotConnectionProfile::Fake { probe: None, .. } => Ok(ConnectionContext {
            fingerprint: hex::encode(h.finalize()),
            installed: false,
            supported: false,
        }),
    }
}
fn path_identity(h: &mut Sha256, path: &Path) -> Result<(), PilotApiError> {
    let m = std::fs::symlink_metadata(path).map_err(|_| error())?;
    h.update(path.to_string_lossy().as_bytes());
    h.update(m.len().to_le_bytes());
    permission_identity(h, &m);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        h.update(m.ctime().to_le_bytes());
        h.update(m.ctime_nsec().to_le_bytes());
    }
    h.update(format!("{:?}", m.modified().map_err(|_| error())?).as_bytes());
    if m.file_type().is_symlink() {
        h.update(
            std::fs::read_link(path)
                .map_err(|_| error())?
                .to_string_lossy()
                .as_bytes(),
        );
    }
    Ok(())
}
fn permission_identity(h: &mut Sha256, metadata: &std::fs::Metadata) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        h.update(metadata.mode().to_le_bytes());
        h.update(metadata.uid().to_le_bytes());
        h.update(metadata.gid().to_le_bytes());
        h.update(metadata.ino().to_le_bytes());
        h.update(metadata.dev().to_le_bytes());
    }
    #[cfg(not(unix))]
    h.update([u8::from(metadata.permissions().readonly())]);
}
pub(super) fn descriptor(
    profile: &PilotConnectionProfile,
    ctx: &ConnectionContext,
) -> serde_json::Value {
    let (kind, installation) = match profile {
        PilotConnectionProfile::Fake { .. } => ("fake", profile.id()),
        PilotConnectionProfile::NativeCli {
            installation_id, ..
        } => ("native_cli", installation_id.as_str()),
        PilotConnectionProfile::Api { .. } => ("api", profile.id()),
    };
    json!({"connectionId":profile.id(),"installationId":installation,"kind":kind,"contextFingerprint":ctx.fingerprint,"installed":ctx.installed,"liveQualified":false})
}
pub(super) fn fixture(profile: &PilotConnectionProfile) -> Option<&FakeProbeConfig> {
    match profile {
        PilotConnectionProfile::Fake {
            probe: Some(config),
            ..
        } => Some(config),
        _ => None,
    }
}
