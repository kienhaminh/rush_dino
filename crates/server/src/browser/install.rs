//! The pinned agent-browser binary: RushDino downloads the build for this platform from the npm
//! registry the first time a bot uses the browser, checks it against the integrity hash pinned
//! here, and keeps it under the runtime home. Nothing is installed globally and no package
//! manager runs.
//!
//! Bumping the version: take each platform package's `dist.integrity` from
//! `https://registry.npmjs.org/@agent-browser/cli-<platform>/<version>` and check that its npm
//! provenance names `github.com/vercel-labs/agent-browser`.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use base64::Engine as _;
use sha2::{Digest, Sha512};

use rushdino_common::{AppError, Result};

pub(crate) const VERSION: &str = "0.45.0";

/// The npm packages of [`VERSION`], with the `sha512-…` integrity npm publishes for each.
const PACKAGES: &[(&str, &str)] = &[
    (
        "darwin-arm64",
        "sha512-5oXJso0waXDJ4JhRlf0HMFWPfzCVGCDsAmQKrN05cDluqCCUj55ImWK0XEtiFkjwdJDpHJIJV3f6OOJD+K85Bg==",
    ),
    (
        "darwin-x64",
        "sha512-ILY9co+hxsupMFvKsh+qi3+5I2QiDM44eEgf/3S8scKpP4rVX/vXEk6gScJQ9fw4qQyg37A58JLqbVSZbKUsbw==",
    ),
    (
        "linux-x64-gnu",
        "sha512-3Ep+BDxFHLEqPElw/68w1OWJNs+/ucQ9RvJ47O2weqsXCLvjiDF2pmVhteXcMgbH0hUI3QK6+LG3/2ZIuC2jBQ==",
    ),
    (
        "linux-arm64-gnu",
        "sha512-CpYFt3QaKtnKoytgXHt/pdQjN5ZSC179YrXXhLATEGxNhyJgfuSyHGPrAtfSJ1EKDEWwhcf7Lm1yn7UKBiT8XQ==",
    ),
    (
        "linux-x64-musl",
        "sha512-Tv3kZpTPFUZ7HFJj4yv5RX7ZkYaopnV9ARanKqpNI2H+hyHpV1Nb9icVLyshZdUCMRyU5rem6+YD5ZIXjv2HOg==",
    ),
    (
        "linux-arm64-musl",
        "sha512-LN9wXyxic18Lotfdm0K3KN/Q5dHkYJgXL+ppx4PyGMe2p0mGdOmvQsrNLF+e2iyk9+KLWWN8Y7DnJ9kejrGs3w==",
    ),
    (
        "win32-x64-msvc",
        "sha512-rxOyErhSwNpEh9o+fJke8NCGrVRJ0j3BtdsX7HV5qpHq2OE0UDPgkIZFPaz+bzjRLCmqTNXLh20NAFqWDYXoRQ==",
    ),
];

/// A package tarball is about 8 MB; anything far larger is not the build we pinned.
const MAX_TARBALL_BYTES: usize = 64 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;

/// The npm platform package name for this machine, such as `darwin-arm64`.
pub(crate) fn platform() -> Option<&'static str> {
    let libc = if cfg!(target_env = "musl") {
        "musl"
    } else {
        "gnu"
    };
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "x86_64") if libc == "gnu" => "linux-x64-gnu",
        ("linux", "aarch64") if libc == "gnu" => "linux-arm64-gnu",
        ("linux", "x86_64") => "linux-x64-musl",
        ("linux", "aarch64") => "linux-arm64-musl",
        // Windows on ARM runs the x64 build, as the npm package does.
        ("windows", "x86_64" | "aarch64") => "win32-x64-msvc",
        _ => return None,
    };
    Some(name)
}

fn binary_name() -> &'static str {
    if cfg!(windows) {
        "agent-browser.exe"
    } else {
        "agent-browser"
    }
}

/// Where the pinned build lives under the runtime home.
pub(crate) fn managed_path(data_dir: &Path) -> PathBuf {
    data_dir
        .join("tools")
        .join("agent-browser")
        .join(VERSION)
        .join(binary_name())
}

fn tarball_url(platform: &str) -> String {
    format!(
        "https://registry.npmjs.org/@agent-browser/cli-{platform}/-/cli-{platform}-{VERSION}.tgz"
    )
}

/// The pinned build's path, downloading it first when it is not there yet.
pub(crate) async fn ensure_installed(data_dir: &Path) -> Result<PathBuf> {
    let path = managed_path(data_dir);
    if path.is_file() {
        return Ok(path);
    }
    let platform = platform().ok_or_else(|| {
        AppError::Agent(format!(
            "agent-browser has no build for {} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    })?;
    let integrity = PACKAGES
        .iter()
        .find(|(name, _)| *name == platform)
        .map(|(_, integrity)| *integrity)
        .ok_or_else(|| AppError::Agent(format!("no pinned agent-browser for {platform}")))?;
    tracing::info!(version = VERSION, platform, "downloading agent-browser");
    let tarball = download(&tarball_url(platform)).await?;
    install_tarball(&tarball, integrity, &path)?;
    Ok(path)
}

async fn download(url: &str) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| AppError::Agent(format!("agent-browser download: {e}")))?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| AppError::Agent(format!("agent-browser download failed: {e}")))?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| AppError::Agent(format!("agent-browser download failed: {e}")))?
    {
        if bytes.len() + chunk.len() > MAX_TARBALL_BYTES {
            return Err(AppError::Agent(
                "agent-browser download is larger than expected".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Checks `tarball` against `integrity`, then writes its binary to `dest` (atomically, executable).
pub(crate) fn install_tarball(tarball: &[u8], integrity: &str, dest: &Path) -> Result<()> {
    if sha512_integrity(tarball) != integrity {
        return Err(AppError::Agent(
            "agent-browser download does not match the pinned build; not installed".into(),
        ));
    }
    let wanted = format!("package/bin/{}", binary_name());
    let binary = extract_file(tarball, &wanted)?
        .ok_or_else(|| AppError::Agent(format!("agent-browser package has no {wanted}")))?;
    let dir = dest
        .parent()
        .ok_or_else(|| AppError::Agent("agent-browser install path has no folder".into()))?;
    std::fs::create_dir_all(dir)?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut staged, &binary)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    staged
        .persist(dest)
        .map_err(|e| AppError::Agent(format!("agent-browser install: {e}")))?;
    Ok(())
}

pub(crate) fn sha512_integrity(bytes: &[u8]) -> String {
    format!(
        "sha512-{}",
        base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes))
    )
}

/// The bytes of the regular file `wanted` in a gzipped tar, read from verified bytes only.
pub(crate) fn extract_file(tgz: &[u8], wanted: &str) -> Result<Option<Vec<u8>>> {
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(tgz)
        .take(MAX_BINARY_BYTES * 2)
        .read_to_end(&mut tar)
        .map_err(|e| AppError::Agent(format!("agent-browser package is not gzip: {e}")))?;
    let mut at = 0usize;
    let mut long_name: Option<String> = None;
    while at + 512 <= tar.len() {
        let header = &tar[at..at + 512];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let size = octal(&header[124..136])?;
        let body = at + 512;
        let end = body
            .checked_add(usize::try_from(size).map_err(|_| bad_tar())?)
            .filter(|end| *end <= tar.len())
            .ok_or_else(bad_tar)?;
        let kind = header[156];
        let name = match long_name.take() {
            Some(name) => name,
            None => {
                let prefix = c_string(&header[345..500]);
                let base = c_string(&header[0..100]);
                if prefix.is_empty() {
                    base
                } else {
                    format!("{prefix}/{base}")
                }
            }
        };
        match kind {
            // A pax header may carry the next entry's path.
            b'x' => long_name = pax_path(&tar[body..end]),
            b'0' | 0 if name == wanted => {
                if size > MAX_BINARY_BYTES {
                    return Err(bad_tar());
                }
                return Ok(Some(tar[body..end].to_vec()));
            }
            _ => {}
        }
        at = body + usize::try_from(size.div_ceil(512) * 512).map_err(|_| bad_tar())?;
    }
    Ok(None)
}

fn bad_tar() -> AppError {
    AppError::Agent("agent-browser package is not a valid tar".into())
}

fn octal(field: &[u8]) -> Result<u64> {
    let text = c_string(field);
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| bad_tar())
}

fn c_string(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn pax_path(records: &[u8]) -> Option<String> {
    String::from_utf8_lossy(records).lines().find_map(|line| {
        let (_, record) = line.split_once(' ')?;
        record.strip_prefix("path=").map(str::to_owned)
    })
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
