use super::*;

fn root(path: &Path) -> Root {
    Root {
        project_id: "project".into(),
        name: "linked".into(),
        display_name: "Repository".into(),
        path: path.to_path_buf(),
    }
}

#[test]
fn listing_reports_file_and_aggregate_content_limits() {
    let files = tempfile::tempdir().unwrap();
    for index in 0..=MAX_DOCUMENTS {
        std::fs::write(files.path().join(format!("{index:04}.md")), "").unwrap();
    }
    let listing = list(&[root(files.path())]);
    assert_eq!(listing.items.len(), MAX_DOCUMENTS);
    assert!(listing.truncated);
    assert!(!listing.warnings.is_empty());

    let bytes = tempfile::tempdir().unwrap();
    for index in 0..33 {
        std::fs::File::create(bytes.path().join(format!("{index:02}.md")))
            .unwrap()
            .set_len(index::MAX_FILE_BYTES)
            .unwrap();
    }
    let listing = list(&[root(bytes.path())]);
    assert!(listing.truncated);
    assert_eq!(listing.items.len(), 32);
    assert_eq!(
        listing.items.iter().map(|item| item.bytes).sum::<u64>(),
        MAX_DOCUMENT_BYTES
    );
}

#[test]
fn oversized_files_have_bounded_warnings_and_invalid_utf8_cannot_be_read() {
    let files = tempfile::tempdir().unwrap();
    for index in 0..50 {
        std::fs::File::create(files.path().join(format!("large-{index}.md")))
            .unwrap()
            .set_len(index::MAX_FILE_BYTES + 1)
            .unwrap();
    }
    let listing = list(&[root(files.path())]);
    assert!(listing.items.is_empty());
    assert_eq!(listing.warnings.len(), MAX_WARNINGS + 1);
    assert_eq!(
        listing.warnings.last().unwrap(),
        "Additional scan warnings omitted."
    );

    std::fs::write(files.path().join("invalid.md"), [0xff, 0xfe]).unwrap();
    assert!(read(&root(files.path()), "invalid.md").is_err());
}
