//! The remote port's certificate for `tls`: a chain of the operator's own (`[remote] tls_cert` and
//! `tls_key`, checked by desktops like any web certificate), else one the server makes once under
//! `<home>/tls/` and desktops pin through their connect code. The key stays in that folder,
//! which bots cannot reach (`shell_guard::RUNTIME_PRIVATE`).

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::Datelike as _;
use rushdino_common::{config::RemoteConfig, AppError, Result};
use rustls_pki_types::{pem::PemObject as _, CertificateDer, PrivateKeyDer};

/// The folder under the runtime home that holds a certificate the server made.
pub(crate) const DIR: &str = "tls";
const CERT_FILE: &str = "server-cert.pem";
const KEY_FILE: &str = "server-key.pem";
/// How long a made certificate is valid. Desktops pin its key and ignore the dates, so this
/// only keeps other tools from calling it expired.
const VALID_YEARS: i32 = 20;

pub(crate) struct Material {
    pub(crate) config: Arc<rustls::ServerConfig>,
    /// The pin desktops keep; `None` for the operator's own certificate.
    pub(crate) pin: Option<String>,
}

/// The certificate to serve. `names` go into a newly made certificate as its names.
pub(crate) fn load(remote: &RemoteConfig, home: &Path, names: &[String]) -> Result<Material> {
    match (&remote.tls_cert, &remote.tls_key) {
        (Some(cert), Some(key)) => {
            let (chain, key) = read_pem(cert, key)?;
            Ok(Material {
                config: server_config(chain, key)?,
                pin: None,
            })
        }
        (None, None) => {
            let dir = home.join(DIR);
            let (cert, key) = (dir.join(CERT_FILE), dir.join(KEY_FILE));
            if !(cert.is_file() && key.is_file()) {
                make(&dir, names)?;
                tracing::info!(dir = %dir.display(), "made the remote port's certificate");
            }
            let (chain, key) = read_pem(&cert, &key)?;
            let pin = chain
                .first()
                .and_then(|leaf| rushdino_security::tls_pin::certificate_pin(leaf))
                .ok_or_else(|| invalid(&cert, "holds no certificate"))?;
            Ok(Material {
                config: server_config(chain, key)?,
                pin: Some(pin),
            })
        }
        _ => Err(AppError::Validation(
            "[remote] needs both tls_cert and tls_key, or neither (the server then makes its own)"
                .to_owned(),
        )),
    }
}

fn make(dir: &Path, names: &[String]) -> Result<()> {
    let failed = |error: rcgen::Error| {
        AppError::Agent(format!(
            "cannot make the remote port's certificate: {error}"
        ))
    };
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(failed)?;
    let mut sans: Vec<String> = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    for name in names {
        if !sans.contains(name) {
            sans.push(name.clone());
        }
    }
    let mut params = rcgen::CertificateParams::new(sans).map_err(failed)?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "RushDino server");
    let year = chrono::Utc::now().year();
    params.not_before = rcgen::date_time_ymd(year - 1, 1, 1);
    params.not_after = rcgen::date_time_ymd(year + VALID_YEARS, 1, 1);
    let cert = params.self_signed(&key).map_err(failed)?;

    create_private_dir(dir)?;
    write_private(&dir.join(KEY_FILE), key.serialize_pem().as_bytes())?;
    write_private(&dir.join(CERT_FILE), cert.pem().as_bytes())?;
    Ok(())
}

fn read_pem(
    cert: &Path,
    key: &Path,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let chain = CertificateDer::pem_file_iter(cert)
        .map_err(|error| invalid(cert, &error.to_string()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| invalid(cert, &error.to_string()))?;
    if chain.is_empty() {
        return Err(invalid(cert, "holds no certificate"));
    }
    let key =
        PrivateKeyDer::from_pem_file(key).map_err(|error| invalid(key, &error.to_string()))?;
    Ok((chain, key))
}

fn server_config(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<Arc<rustls::ServerConfig>> {
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| AppError::Agent(format!("TLS setup failed: {error}")))?
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .map_err(|error| {
        AppError::Validation(format!(
            "the remote port's certificate and key do not fit together: {error}"
        ))
    })?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

fn invalid(path: &Path, why: &str) -> AppError {
    AppError::Validation(format!("cannot read {}: {why}", path.display()))
}

fn create_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `bytes` readable only by this user, replacing `path` whole.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}
