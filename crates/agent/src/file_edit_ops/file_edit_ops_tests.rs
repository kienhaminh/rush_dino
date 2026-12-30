use super::*;
use std::path::PathBuf;

fn fixture(content: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.txt");
    std::fs::write(&path, content).unwrap();
    let path = path.canonicalize().unwrap();
    (dir, path)
}

#[tokio::test]
async fn read_strips_a_utf8_bom_and_handles_mixed_line_endings() {
    let (_dir, path) = fixture(b"\xef\xbb\xbfalpha\r\nbeta\n");
    assert_eq!(
        read_file(&path, 0, 10).await.unwrap(),
        "1\talpha\n2\tbeta\n"
    );
}

#[tokio::test]
async fn binary_files_are_refused_by_read() {
    for (bytes, diagnostic) in [
        (b"\x89PNG\r\n\x1a\n\0\0\0".as_slice(), "binary"),
        (b"PNG\0\x01\x02".as_slice(), "binary"),
        ([0xff, 0xfe, 0x41].as_slice(), "UTF-8"),
    ] {
        let (_dir, path) = fixture(bytes);
        let read_error = read_file(&path, 0, 10).await.unwrap_err().to_string();
        assert!(read_error.contains(diagnostic), "{read_error}");
        if bytes.starts_with(b"\x89PNG") {
            assert!(read_error.contains("is a binary file"), "{read_error}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[tokio::test]
async fn a_long_file_is_paginated_with_the_next_offset() {
    let text: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    let (_dir, path) = fixture(text.as_bytes());
    let page = read_file(&path, 10, 5).await.unwrap();
    assert!(page.starts_with("11\tl11\n"), "{page}");
    assert!(
        page.contains("[lines 11-15 of 30 total; continue with offset 15]"),
        "{page}"
    );
}

#[test]
fn operator_owned_runtime_paths_are_closed_to_file_tools() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    std::fs::write(home.join("credentials.toml"), "secret = 'x'\n").unwrap();
    std::fs::create_dir(home.join("updates")).unwrap();
    std::fs::write(home.join("updates/pending.json"), "{}").unwrap();
    std::fs::create_dir_all(home.join("tmp/uploads")).unwrap();
    std::fs::create_dir_all(home.join("tmp/telegram/media")).unwrap();
    std::fs::write(home.join("tmp/uploads/part.bin"), "part").unwrap();
    std::fs::write(home.join("tmp/telegram/media/x.bin"), "media").unwrap();
    std::fs::create_dir_all(home.join("backups/db")).unwrap();
    std::fs::write(home.join("backups/db/data.db.pre-migrate-1"), "old db").unwrap();

    for target in [
        home.join("credentials.toml"),
        home.join("updates/pending.json"),
        home.join("updates/restart-request"),
        home.join("updates/nested/new.json"),
        home.join("./updates/settings.json"),
        home.join("tmp/uploads/part.bin"),
        home.join("tmp/telegram/media/x.bin"),
        home.join("backups/db/data.db.pre-migrate-1"),
    ] {
        assert!(is_read_denied(&target, home), "{target:?}");
    }

    for allowed in [
        "notes.md",
        "updates-notes.md",
        "tmp-notes.md",
        "backups-notes.md",
        ".env.example",
    ] {
        assert!(!is_read_denied(&home.join(allowed), home), "{allowed}");
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(home.join("updates"), home.join("alias")).unwrap();
        assert!(is_read_denied(&home.join("alias/apply-request"), home));
    }
}
