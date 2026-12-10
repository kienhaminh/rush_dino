use super::*;
use std::{
    collections::HashSet,
    io::{Cursor, Read, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

pub(super) fn path_ok(path: &str) -> bool {
    crate::spaces::clean_path(path).is_ok_and(|p| p == path)
        && path.split('/').all(|part| {
            !part.starts_with('.')
                && !part.ends_with([' ', '.'])
                && part.len() <= 255
                && !part.contains(':')
                && !part.chars().any(char::is_control)
        })
}

pub(super) fn pack(files: &Files) -> Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        writer
            .start_file(
                path,
                SimpleFileOptions::default()
                    .last_modified_time(zip::DateTime::default())
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .map_err(invalid)?;
        writer.write_all(bytes)?;
    }
    Ok(writer.finish().map_err(invalid)?.into_inner())
}

pub(super) fn unpack(bytes: &[u8]) -> Result<Files> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(invalid)?;
    if zip.len() > MAX_FILES {
        return Err(invalid("too many bundle files"));
    }
    let mut files = Files::new();
    let mut seen = HashSet::new();
    let mut total = 0;
    for n in 0..zip.len() {
        let entry = zip.by_index(n).map_err(invalid)?;
        let path = entry.name().trim_end_matches('/').to_owned();
        let mode = entry.unix_mode().unwrap_or_default() & 0o170000;
        if !path_ok(&path)
            || !seen.insert(path.to_lowercase())
            || !matches!(mode, 0 | 0o100000 | 0o040000)
        {
            return Err(invalid("duplicate, unsafe or non-regular ZIP entry"));
        }
        if entry.is_dir() {
            continue;
        }
        if entry.size() > (MAX_BYTES - total) as u64 {
            return Err(invalid("bundle exceeds 24 MiB"));
        }
        let mut data = Vec::new();
        entry
            .take((MAX_BYTES - total + 1) as u64)
            .read_to_end(&mut data)?;
        total += data.len();
        if total > MAX_BYTES {
            return Err(invalid("bundle exceeds 24 MiB"));
        }
        files.insert(path, data);
    }
    let index = files
        .get("index.md")
        .ok_or_else(|| invalid("OKF bundle requires index.md"))?;
    let index = std::str::from_utf8(index).map_err(invalid)?;
    let meta = frontmatter(index)?;
    if !meta
        .get("okf_version")
        .is_some_and(|v| v.as_str() == Some("0.3") || v.as_f64() == Some(0.3))
    {
        return Err(invalid("index.md must declare okf_version 0.3"));
    }
    if let Some(bytes) = files.get(MANIFEST) {
        let manifest: Manifest = serde_json::from_slice(bytes).map_err(invalid)?;
        if manifest.files.len() + 1 != files.len()
            || manifest.files.iter().any(|(path, digest)| {
                path == MANIFEST || files.get(path).is_none_or(|b| &sha256_hex(b) != digest)
            })
        {
            return Err(invalid("bundle checksum mismatch"));
        }
    }
    Ok(files)
}

/// Materialize under a private staging directory before any Space row becomes visible.
fn stage(root: &Path, files: &Files) -> Result<tempfile::TempDir> {
    let stage = tempfile::tempdir_in(root)?;
    for (path, bytes) in files {
        let target = stage.path().join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut f = std::fs::File::create_new(&target)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    Ok(stage)
}

/// Publish one complete directory. A retry may encounter the exact files from a
/// previous interrupted import. Never adopt a directory with extra or changed files.
pub(super) fn install(root: &Path, destination: &Path, files: &Files) -> Result<()> {
    match std::fs::symlink_metadata(destination) {
        Ok(meta) if meta.is_dir() => {
            let mut seen = 0;
            let mut dirs = vec![destination.to_path_buf()];
            while let Some(dir) = dirs.pop() {
                for entry in std::fs::read_dir(dir)? {
                    let entry = entry?;
                    let path = entry.path();
                    let kind = entry.file_type()?;
                    let relative = path
                        .strip_prefix(destination)
                        .map_err(invalid)?
                        .to_str()
                        .ok_or_else(|| invalid("unexpected imported filename"))?;
                    if kind.is_dir() && files.keys().any(|f| f.starts_with(&format!("{relative}/")))
                    {
                        dirs.push(path);
                        continue;
                    }
                    let expected = files
                        .get(relative)
                        .ok_or_else(|| invalid("unexpected file in interrupted import"))?;
                    if !kind.is_file()
                        || entry.metadata()?.len() != expected.len() as u64
                        || std::fs::read(&path)? != *expected
                    {
                        return Err(invalid("interrupted import differs from archive"));
                    }
                    seen += 1;
                }
            }
            if seen != files.len() {
                return Err(invalid("incomplete imported directory"));
            }
        }
        Ok(_) => return Err(invalid("managed import destination is not a directory")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let staging = stage(root, files)?;
            std::fs::rename(staging.path(), destination)?;
            #[cfg(unix)]
            std::fs::File::open(root)?.sync_all()?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_escape_and_changed_manifest_before_publication() {
        for path in [
            "../outside",
            "/root",
            "a/../b",
            ".git/data",
            "c:\\file",
            "a//b",
        ] {
            assert!(!path_ok(path), "{path}");
            let mut files = Files::new();
            files.insert(path.to_owned(), b"x".to_vec());
            assert!(unpack(&pack(&files).unwrap()).is_err());
        }
        let mut files = Files::new();
        files.insert(
            "index.md".into(),
            b"---\nokf_version: '0.3'\n---\n# Test\n".to_vec(),
        );
        let mut manifest = Manifest::default();
        manifest.files.insert("index.md".into(), "bad hash".into());
        files.insert(MANIFEST.into(), serde_json::to_vec(&manifest).unwrap());
        assert!(unpack(&pack(&files).unwrap()).is_err());
    }
}
