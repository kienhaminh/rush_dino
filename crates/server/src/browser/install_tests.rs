use std::io::Write as _;

use super::*;

/// A gzipped tar holding `files` as regular files, the way npm packs a package.
fn tgz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = Vec::new();
    for (name, body) in files {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..107].copy_from_slice(b"0000755");
        let size = format!("{:011o}", body.len());
        header[124..135].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        header[257..262].copy_from_slice(b"ustar");
        tar.extend_from_slice(&header);
        tar.extend_from_slice(body);
        tar.resize(tar.len().div_ceil(512) * 512, 0);
    }
    tar.extend_from_slice(&[0u8; 1024]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

#[test]
fn installs_the_binary_of_a_package_that_matches_its_pin() {
    let wanted = format!("package/bin/{}", binary_name());
    let package = tgz(&[
        ("package/package.json", b"{}"),
        (wanted.as_str(), b"#!/bin/sh\necho agent-browser\n"),
        ("package/README.md", b"readme"),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let dest = managed_path(dir.path());
    install_tarball(&package, &sha512_integrity(&package), &dest).unwrap();
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        b"#!/bin/sh\necho agent-browser\n"
    );
    assert!(dest.ends_with(format!("tools/agent-browser/{VERSION}/{}", binary_name())));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dest).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}

#[test]
fn refuses_a_package_that_does_not_match_its_pin() {
    let wanted = format!("package/bin/{}", binary_name());
    let package = tgz(&[(wanted.as_str(), b"evil")]);
    let other = tgz(&[(wanted.as_str(), b"good")]);
    let dir = tempfile::tempdir().unwrap();
    let dest = managed_path(dir.path());
    let err = install_tarball(&package, &sha512_integrity(&other), &dest).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
    assert!(!dest.exists());
}

#[test]
fn finds_nothing_in_a_package_without_the_binary() {
    let package = tgz(&[("package/package.json", b"{}")]);
    assert_eq!(
        extract_file(&package, "package/bin/agent-browser").unwrap(),
        None
    );
    assert!(extract_file(b"not gzip", "x").is_err());
}

#[test]
fn every_supported_platform_has_a_pin() {
    for (name, integrity) in PACKAGES {
        assert!(integrity.starts_with("sha512-"), "{name}");
        assert!(tarball_url(name).ends_with(&format!("cli-{name}-{VERSION}.tgz")));
    }
    if let Some(platform) = platform() {
        assert!(PACKAGES.iter().any(|(name, _)| *name == platform));
    }
}
