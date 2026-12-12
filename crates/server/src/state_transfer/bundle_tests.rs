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

fn compressed_stream(data: &[u8]) -> (Vec<u8>, [u8; 32]) {
    let key = random_key();
    let (mut header, _) = new_header(manifest(), &BundleKey::Raw(key));
    header.enable_compression();
    let mut writer = SealingWriter::create(Vec::new(), &header, &key).unwrap();
    writer.write_all(data).unwrap();
    (writer.finish().unwrap(), key)
}

fn open_stream(bytes: &[u8], key: &[u8; 32]) -> io::Result<Vec<u8>> {
    let mut input = Cursor::new(bytes);
    let (header, raw) = read_header(&mut input)?;
    let mut reader = OpeningReader::new(input, &header, raw, key)?;
    let mut result = Vec::new();
    reader.read_to_end(&mut result)?;
    Ok(result)
}

// Build authenticated frames to exercise the decoder independently of the encoder.
fn encoded_frame(payload: &[u8]) -> (Vec<u8>, [u8; 32]) {
    let key = random_key();
    let (mut header, _) = new_header(manifest(), &BundleKey::Raw(key));
    header.enable_compression();
    let raw = serde_json::to_vec(&header).unwrap();
    let mut frame = payload.to_vec();
    cipher(&key)
        .seal_in_place_append_tag(
            nonce(&nonce_prefix(&header).unwrap(), 0, true),
            Aad::from(&raw),
            &mut frame,
        )
        .unwrap();
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&raw);
    bytes.push(1);
    bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&frame);
    (bytes, key)
}

#[test]
fn compression_round_trips_mixed_frames_and_sensitive_boundaries() {
    let key = random_key();
    let (mut header, _) = new_header(manifest(), &BundleKey::Raw(key));
    header.enable_compression();
    let mut writer = SealingWriter::create(Vec::new(), &header, &key).unwrap();
    let repeated = vec![7; CHUNK_BYTES];
    let varied = random::<CHUNK_BYTES>();
    writer.write_all(&repeated).unwrap();
    writer.set_sensitive(true).unwrap();
    writer.write_all(&repeated).unwrap();
    writer.set_sensitive(false).unwrap();
    writer.write_all(&varied).unwrap();
    let bytes = writer.finish().unwrap();
    let expected = [repeated.as_slice(), repeated.as_slice(), varied.as_slice()].concat();
    assert_eq!(open_stream(&bytes, &key).unwrap(), expected);
    // The sensitive frame is uncompressed despite being highly compressible.
    let mut input = Cursor::new(&bytes);
    let (header, raw) = read_header(&mut input).unwrap();
    let mut markers = Vec::new();
    for counter in 0..3 {
        let mut head = [0; 5];
        input.read_exact(&mut head).unwrap();
        let mut frame = vec![0; u32::from_le_bytes(head[1..].try_into().unwrap()) as usize];
        input.read_exact(&mut frame).unwrap();
        let plain = cipher(&key)
            .open_in_place(
                nonce(&nonce_prefix(&header).unwrap(), counter, head[0] == 1),
                Aad::from(&raw),
                &mut frame,
            )
            .unwrap();
        markers.push(plain[0]);
    }
    assert_eq!(markers, [1, 0, 0]);
}

#[test]
fn compressed_frames_reject_tampering_trailing_data_and_expansion() {
    let (mut bytes, key) = compressed_stream(&vec![9; CHUNK_BYTES]);
    assert_eq!(open_stream(&bytes, &key).unwrap(), vec![9; CHUNK_BYTES]);
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    assert!(open_stream(&bytes, &key).is_err());
    for payload in [&[2][..], &[1, 0xff][..]] {
        let (bytes, key) = encoded_frame(payload);
        assert!(open_stream(&bytes, &key).is_err());
    }
    for (size, trailing) in [(CHUNK_BYTES, true), (CHUNK_BYTES + 1, false)] {
        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&vec![1; size]).unwrap();
        let mut payload = vec![1];
        payload.extend(encoder.finish().unwrap());
        if trailing {
            payload.push(0);
        }
        let (bytes, key) = encoded_frame(&payload);
        assert!(open_stream(&bytes, &key).is_err());
    }
}
