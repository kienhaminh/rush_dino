use super::*;
use std::{
    collections::HashSet,
    io::{Cursor, Read},
};
use zip::ZipArchive;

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

#[cfg(test)]
fn pack(files: &Files) -> Result<Vec<u8>> {
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};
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
