use std::io::Cursor;

use super::*;

fn manifest() -> Manifest {
    Manifest {
        schema_version: 42,
        server_name: "mac".into(),
        ..Manifest::default()
    }
}

/// A bundle with one folder and two files, and the key that opens it.
fn sample(key: &BundleKey) -> Vec<u8> {
    let (header, secret) = new_header(manifest(), key);
    let sealing = SealingWriter::create(Vec::new(), &header, &secret).unwrap();
    let mut entries = EntryWriter::new(sealing);
    entries.dir("home/work").unwrap();
    entries
        .file("home/work/a.txt", 0o644, 5, &mut Cursor::new(b"hello"))
        .unwrap();
    // Larger than one frame, so the stream has several.
    let big = vec![7u8; 200 * 1024];
    entries
        .file(
            "database/data.db",
            0o600,
            big.len() as u64,
            &mut Cursor::new(big),
        )
        .unwrap();
    entries.finish().unwrap().finish().unwrap()
}

fn open(bytes: &[u8], key: &BundleKey) -> std::io::Result<Vec<(Entry, Vec<u8>)>> {
    let mut input = Cursor::new(bytes);
    let (header, raw) = read_header(&mut input)?;
    let secret = derive(&header.kdf, key)?;
    let mut entries = EntryReader::new(OpeningReader::new(input, &header, raw, &secret)?);
    let mut out = Vec::new();
    while let Some(entry) = entries.next_entry()? {
        let mut content = Vec::new();
        if matches!(entry, Entry::File { .. }) {
            entries.copy_file(&mut content)?;
        }
        out.push((entry, content));
    }
    Ok(out)
}

#[test]
fn a_bundle_opens_with_its_key_and_gives_back_every_entry() {
    let key = BundleKey::Raw(random_key());
    let bytes = sample(&key);
    let (header, _) = read_header(&mut Cursor::new(&bytes)).unwrap();
    assert_eq!(header.manifest.server_name, "mac");
    assert_eq!(header.manifest.schema_version, 42);
    let entries = open(&bytes, &key).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[0].0,
        Entry::Dir {
            path: "home/work".into()
        }
    );
    assert_eq!(
        entries[1].0,
        Entry::File {
            path: "home/work/a.txt".into(),
            mode: 0o644,
            size: 5
        }
    );
    assert_eq!(entries[1].1, b"hello");
    assert_eq!(entries[2].1.len(), 200 * 1024);
}

#[test]
fn a_passphrase_bundle_opens_only_with_its_passphrase() {
    let key = BundleKey::Passphrase("correct horse".into());
    let bytes = sample(&key);
    assert_eq!(open(&bytes, &key).unwrap().len(), 3);
    let wrong = open(&bytes, &BundleKey::Passphrase("wrong".into())).unwrap_err();
    assert!(wrong.to_string().contains("wrong"), "{wrong}");
    let raw = open(&bytes, &BundleKey::Raw(random_key())).unwrap_err();
    assert!(raw.to_string().contains("passphrase"), "{raw}");
}

#[test]
fn a_wrong_key_changed_header_cut_file_or_extra_bytes_are_refused() {
    let key = BundleKey::Raw(random_key());
    let bytes = sample(&key);
    assert!(open(&bytes, &BundleKey::Raw(random_key())).is_err());

    // The manifest is authenticated with every frame.
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let at = text.find("\"mac\"").unwrap();
    let mut changed = bytes.clone();
    changed[at + 1] = b'n';
    assert!(open(&changed, &key).is_err());

    for cut in [bytes.len() - 1, bytes.len() / 2, 20] {
        let error = open(&bytes[..cut], &key).unwrap_err();
        assert!(!error.to_string().is_empty());
    }

    let mut extra = bytes.clone();
    extra.push(0);
    let error = open(&extra, &key).unwrap_err();
    assert!(error.to_string().contains("after its end"), "{error}");

    let mut flipped = bytes.clone();
    let last = flipped.len() - 3;
    flipped[last] ^= 1;
    assert!(open(&flipped, &key).is_err());
}

#[test]
fn something_else_is_not_taken_for_a_bundle() {
    let error = read_header(&mut Cursor::new(b"PK\x03\x04 not a bundle")).unwrap_err();
    assert!(error.to_string().contains("not a RushDino state bundle"));
}

#[test]
fn unsafe_paths_are_refused_when_written_and_read() {
    for path in ["", "/etc/passwd", "a/../b", "./a", "a//b", "a\\b", "a/."] {
        assert!(check_path(path).is_err(), "{path:?}");
    }
    assert!(check_path("home/space-files/x/.rushdino/trash").is_ok());
    let mut writer = EntryWriter::new(Vec::new());
    assert!(writer.dir("../escape").is_err());
}

#[test]
fn a_file_that_shrinks_while_copied_fails_the_bundle() {
    let mut writer = EntryWriter::new(Vec::new());
    let error = writer
        .file("home/work/a", 0o644, 10, &mut Cursor::new(b"short"))
        .unwrap_err();
    assert!(error.to_string().contains("changed while it was copied"));
}

#[test]
fn transfer_keys_are_read_from_base64() {
    let key = random_key();
    let text = base64::engine::general_purpose::STANDARD.encode(key);
    assert!(matches!(BundleKey::from_base64(&text), Ok(BundleKey::Raw(k)) if k == key));
    assert!(BundleKey::from_base64("c2hvcnQ=").is_err());
}
