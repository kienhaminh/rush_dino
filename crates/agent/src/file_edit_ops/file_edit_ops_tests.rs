use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::file_state::StalePolicy;

fn edit(old: &str, new: &str) -> Edit {
    Edit {
        old_text: old.to_owned(),
        new_text: new.to_owned(),
        replace_all: false,
    }
}

const SESSION: &str = "agent|0|conv";

fn fixture(content: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.txt");
    std::fs::write(&path, content).unwrap();
    let path = path.canonicalize().unwrap();
    (dir, path)
}

async fn read(states: &FileStateStore, path: &Path) -> String {
    read_file(states, SESSION, path, 0, 2000).await.unwrap()
}

#[test]
fn edits_apply_in_order_and_count_replacements() {
    let applied = apply_edits(
        "a = 1\nb = 2\nb = 2\n",
        &[
            edit("a = 1", "a = 10"),
            Edit {
                replace_all: true,
                ..edit("b = 2", "b = 20")
            },
            edit("a = 10\nb = 20", "a = 11\nb = 20"),
        ],
    )
    .unwrap();
    assert_eq!(applied.text, "a = 11\nb = 20\nb = 20\n");
    assert_eq!(applied.replacements, 4);
}

#[test]
fn an_ambiguous_edit_names_its_index_count_and_candidate_lines() {
    let error = apply_edits("x\nfoo\ny\nfoo\n", &[edit("x", "X"), edit("foo", "bar")]).unwrap_err();
    assert!(error.starts_with("edit 2 of 2:"), "{error}");
    assert!(error.contains("matches 2 times (at lines 2, 4)"), "{error}");
    assert!(error.contains("replace_all"), "{error}");
    assert!(error.contains("No edits were applied"), "{error}");

    let error = apply_edits(
        "alpha beta\n",
        &[edit("alpha beta", "gamma"), edit("beta", "delta")],
    )
    .unwrap_err();
    assert!(error.contains("edit 2 of 2"), "{error}");
    assert!(
        error.contains("earlier edit in this call changed"),
        "{error}"
    );
}

#[test]
fn a_miss_points_at_the_whitespace_insensitive_match() {
    let content = "fn main() {\n    let x = 1;\n    let y = 2;\n}\n";
    let error = apply_edits(content, &[edit("let x = 1;\nlet y = 2;", "")]).unwrap_err();
    assert!(error.contains("not found"), "{error}");
    assert!(error.contains("apart from whitespace at line 2"), "{error}");
    assert!(
        error.contains("2:     let x = 1;\n3:     let y = 2;"),
        "{error}"
    );
}

#[test]
fn empty_and_no_op_edits_are_refused() {
    assert!(apply_edits("a", &[edit("", "b")])
        .unwrap_err()
        .contains("empty"));
    assert!(apply_edits("a", &[edit("a", "a")])
        .unwrap_err()
        .contains("identical"));
    assert!(apply_edits("a", &[]).unwrap_err().contains("at least one"));
}

#[test]
fn the_diff_has_line_numbers_and_is_bounded() {
    let diff = unified_diff("src/a.txt", "one\ntwo\nthree\n", "one\nTWO\nthree\n");
    assert!(
        diff.starts_with("--- a/src/a.txt\n+++ b/src/a.txt\n"),
        "{diff}"
    );
    assert!(diff.contains("@@ -1,3 +1,3 @@"), "{diff}");
    assert!(diff.contains("-two\n+TWO\n"), "{diff}");

    let old: String = (0..5000).map(|i| format!("line {i}\n")).collect();
    let new: String = (0..5000).map(|i| format!("LINE {i}\n")).collect();
    let diff = unified_diff("big.txt", &old, &new);
    assert!(
        diff.lines().count() <= MAX_DIFF_LINES + 1,
        "{}",
        diff.lines().count()
    );
    assert!(diff.len() <= MAX_DIFF_BYTES + 200);
    assert!(diff.contains("diff truncated"), "{diff}");
}

#[test]
fn write_keeps_crlf_bom_and_final_newline_of_the_file_it_replaces() {
    let existing = TextFile::decode("\u{feff}a\r\nb\r\n".as_bytes()).unwrap();
    assert_eq!(existing.ending, LineEnding::Crlf);
    let out = prepare_write(Some(&existing), "x\ny");
    assert_eq!(out, "\u{feff}x\r\ny\r\n".as_bytes());
    assert_eq!(prepare_write(None, "x\ny"), b"x\ny");
}

#[tokio::test]
async fn edit_without_a_read_is_refused_and_after_a_read_succeeds() {
    let (_dir, path) = fixture(b"port = 8080\n");
    let states = FileStateStore::default();
    let error = edit_file(&states, SESSION, &path, "file.txt", &[edit("8080", "9090")])
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("has not been read"), "{error}");

    read_file(&states, "other|1|conv", &path, 0, 10)
        .await
        .unwrap();
    let error = edit_file(&states, SESSION, &path, "file.txt", &[edit("8080", "9090")])
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("has not been read"), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "port = 8080\n");

    read(&states, &path).await;
    let changed = edit_file(&states, SESSION, &path, "file.txt", &[edit("8080", "9090")])
        .await
        .unwrap();
    assert!(
        changed.diff.contains("-port = 8080\n+port = 9090"),
        "{}",
        changed.diff
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "port = 9090\n");

    // The session's own edit counts as seen, so a second edit needs no re-read.
    edit_file(&states, SESSION, &path, "file.txt", &[edit("9090", "7070")])
        .await
        .unwrap();
}

#[tokio::test]
async fn an_external_change_after_the_read_refuses_edit_and_write() {
    let (_dir, path) = fixture(b"one\n");
    let states = FileStateStore::default();
    read(&states, &path).await;
    std::fs::write(&path, "one\ntwo from someone else\n").unwrap();

    let error = edit_file(&states, SESSION, &path, "file.txt", &[edit("one", "1")])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("changed on disk since you last read it"),
        "{error}"
    );
    let error = write_file(&states, SESSION, &path, "file.txt", "mine\n")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("read it again"), "{error}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "one\ntwo from someone else\n"
    );

    read(&states, &path).await;
    write_file(&states, SESSION, &path, "file.txt", "mine\n")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_policy_without_required_reads_still_refuses_stale_writes() {
    let (_dir, path) = fixture(b"one\n");
    let states = FileStateStore::new(StalePolicy {
        edit_requires_read: false,
        overwrite_requires_read: false,
    });
    edit_file(&states, SESSION, &path, "file.txt", &[edit("one", "1")])
        .await
        .unwrap();
    std::fs::write(&path, "changed\n").unwrap();
    assert!(write_file(&states, SESSION, &path, "file.txt", "x")
        .await
        .is_err());
}

#[tokio::test]
async fn a_new_file_needs_no_read_and_can_then_be_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/new.txt");
    let states = FileStateStore::default();
    let changed = write_file(&states, SESSION, &path, "nested/new.txt", "fresh\n")
        .await
        .unwrap();
    assert!(changed.created);
    edit_file(
        &states,
        SESSION,
        &path,
        "nested/new.txt",
        &[edit("fresh", "edited")],
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited\n");
}

#[tokio::test]
async fn a_failed_multi_edit_writes_nothing() {
    let (_dir, path) = fixture(b"a\nb\n");
    let states = FileStateStore::default();
    read(&states, &path).await;
    let error = edit_file(
        &states,
        SESSION,
        &path,
        "file.txt",
        &[edit("a", "A"), edit("missing", "M")],
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("edit 2 of 2: old_text was not found"),
        "{error}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\nb\n");
}

#[tokio::test]
async fn edit_keeps_crlf_bom_and_permissions() {
    let (_dir, path) = fixture("\u{feff}first\r\nsecond\r\n".as_bytes());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751)).unwrap();
    let states = FileStateStore::default();
    read(&states, &path).await;
    edit_file(
        &states,
        SESSION,
        &path,
        "file.txt",
        &[edit("first\nsecond", "first\nmiddle\nsecond")],
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        "\u{feff}first\r\nmiddle\r\nsecond\r\n".as_bytes()
    );
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o751);
}

#[tokio::test]
async fn binary_files_are_refused_by_read_edit_and_write() {
    for (bytes, diagnostic) in [
        (b"\x89PNG\r\n\x1a\n\0\0\0".as_slice(), "binary"),
        (b"PNG\0\x01\x02".as_slice(), "binary"),
        ([0xff, 0xfe, 0x41].as_slice(), "UTF-8"),
    ] {
        let (_dir, path) = fixture(bytes);
        let states = FileStateStore::default();
        let read_error = read_file(&states, SESSION, &path, 0, 10)
            .await
            .unwrap_err()
            .to_string();
        assert!(read_error.contains(diagnostic), "{read_error}");
        if bytes.starts_with(b"\x89PNG") {
            assert!(read_error.contains("is a binary file"), "{read_error}");
        }
        let edit_error = edit_file(&states, SESSION, &path, "f", &[edit("PNG", "JPG")])
            .await
            .unwrap_err()
            .to_string();
        assert!(edit_error.contains(diagnostic), "{edit_error}");
        let write_error = write_file(&states, SESSION, &path, "f", "text")
            .await
            .unwrap_err()
            .to_string();
        assert!(write_error.contains(diagnostic), "{write_error}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[tokio::test]
async fn a_long_file_is_paginated_with_the_next_offset() {
    let text: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    let (_dir, path) = fixture(text.as_bytes());
    let states = FileStateStore::default();
    let page = read_file(&states, SESSION, &path, 10, 5).await.unwrap();
    assert!(page.starts_with("11\tl11\n"), "{page}");
    assert!(
        page.contains("[lines 11-15 of 30 total; continue with offset 15]"),
        "{page}"
    );
}

#[tokio::test]
async fn a_credentials_file_needs_no_read_and_is_never_echoed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".env");
    std::fs::write(&path, "SECRET=real\n").unwrap();
    let states = FileStateStore::default();
    let changed = write_file(&states, SESSION, &path, ".env", "SECRET=new\n")
        .await
        .unwrap();
    assert!(!changed.diff.contains("SECRET"), "{}", changed.diff);
    let error = edit_file(
        &states,
        SESSION,
        &path,
        ".env",
        &[edit("SECRET = new", "x")],
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(!error.contains("SECRET=new"), "{error}");
}

#[test]
fn protect_runtime_config_blocks_credentials_toml() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    std::fs::write(home.join("credentials.toml"), "secret = 'x'\n").unwrap();
    let err = super::protect_runtime_config(&home.join("credentials.toml"), home).unwrap_err();
    assert!(err.to_string().contains("operator-owned"), "{err}");
    assert!(super::protect_runtime_config(&home.join("notes.md"), home).is_ok());
}

#[test]
fn update_state_is_closed_to_file_tools() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    std::fs::create_dir(home.join("updates")).unwrap();
    std::fs::write(home.join("updates/pending.json"), "{}").unwrap();
    for target in [
        home.join("updates/pending.json"),
        home.join("updates/restart-request"),
        home.join("updates/nested/new.json"),
        home.join("./updates/settings.json"),
    ] {
        let err = super::protect_runtime_config(&target, home).unwrap_err();
        assert!(err.to_string().contains("operator-owned"), "{err}");
    }
    assert!(super::is_read_denied(
        &home.join("updates/pending.json"),
        home
    ));
    assert!(super::is_read_denied(
        &home.join("updates/rollback.db"),
        home
    ));
    assert!(super::protect_runtime_config(&home.join("updates-notes.md"), home).is_ok());
}

#[test]
fn server_tmp_is_closed_to_file_tools() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    std::fs::create_dir_all(home.join("tmp/uploads")).unwrap();
    std::fs::create_dir_all(home.join("tmp/telegram/media")).unwrap();
    let upload_part = home.join("tmp/uploads/part.bin");
    let media_part = home.join("tmp/telegram/media/x.bin");
    std::fs::write(&upload_part, "part").unwrap();
    std::fs::write(&media_part, "media").unwrap();
    for target in [&upload_part, &media_part] {
        let err = super::protect_runtime_config(target, home).unwrap_err();
        assert!(err.to_string().contains("operator-owned"), "{err}");
        assert!(super::is_read_denied(target, home));
    }
    assert!(super::protect_runtime_config(&home.join("tmp-notes.md"), home).is_ok());
}

#[test]
fn database_backups_are_closed_to_file_tools() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    std::fs::create_dir_all(home.join("backups/db")).unwrap();
    let backup = home.join("backups/db/data.db.pre-migrate-1");
    std::fs::write(&backup, "old db").unwrap();
    let err = super::protect_runtime_config(&backup, home).unwrap_err();
    assert!(err.to_string().contains("operator-owned"), "{err}");
    assert!(super::is_read_denied(&backup, home));
    assert!(super::protect_runtime_config(&home.join("backups-notes.md"), home).is_ok());
}

#[cfg(unix)]
#[test]
fn a_symlinked_folder_does_not_disguise_update_state() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    std::fs::create_dir(home.join("updates")).unwrap();
    std::os::unix::fs::symlink(home.join("updates"), home.join("alias")).unwrap();
    let err = super::protect_runtime_config(&home.join("alias/apply-request"), home).unwrap_err();
    assert!(err.to_string().contains("operator-owned"), "{err}");
}

#[tokio::test]
async fn edit_matches_lf_old_text_inside_mixed_line_ending_file() {
    let (_dir, path) = fixture(b"lf_top\r\ncrlf_mid\r\ncrlf_end\nlf_bottom\n");
    let states = FileStateStore::default();
    read(&states, &path).await;
    edit_file(
        &states,
        SESSION,
        &path,
        "mixed.txt",
        &[edit(
            "lf_top\ncrlf_mid\ncrlf_end",
            "lf_top\ncrlf_updated\ncrlf_end",
        )],
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"lf_top\r\ncrlf_updated\r\ncrlf_end\nlf_bottom\n"
    );
}

#[tokio::test]
async fn persisted_read_survives_restart_and_catches_offline_mutation() {
    let (_dir, path) = fixture(b"alpha\nbeta\n");
    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());

    let store_before = FileStateStore::with_pool(StalePolicy::default(), pool.clone());
    read(&store_before, &path).await;
    store_before.flush().await;
    drop(store_before);

    // Fresh FileStateStore simulates a server restart with empty in-memory cache.
    let store_after = FileStateStore::with_pool(StalePolicy::default(), pool.clone());
    edit_file(
        &store_after,
        SESSION,
        &path,
        "file.txt",
        &[edit("alpha", "ALPHA")],
    )
    .await
    .expect("persisted read record should allow edit after restart when disk matches");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ALPHA\nbeta\n");
    drop(store_after);

    // External modification while offline must still be rejected using live disk bytes.
    std::fs::write(&path, b"mutated offline\n").unwrap();
    let store_after_mutation = FileStateStore::with_pool(StalePolicy::default(), pool);
    let err = edit_file(
        &store_after_mutation,
        SESSION,
        &path,
        "file.txt",
        &[edit("mutated", "x")],
    )
    .await
    .expect_err("offline mutation must still fail stale check")
    .to_string();
    assert!(err.contains("changed on disk"), "{err}");
}
