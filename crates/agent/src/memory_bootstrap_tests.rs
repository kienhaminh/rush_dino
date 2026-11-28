use super::*;

#[test]
fn resolve_rejects_paths_leaving_the_base() {
    let base = PathBuf::from("/tmp/rushdino");
    for path in [
        "../etc/passwd",
        "subdir/../../etc/passwd",
        "..\\windows\\system32",
        "/etc/passwd",
    ] {
        assert!(resolve_within_boundary(&base, path).is_err(), "{path}");
    }
}

#[test]
fn truncate_preserves_utf8_boundaries() {
    let content = "🎉".repeat(100); // 400 bytes
    let result = truncate_bootstrap_content(&content, "test.md", 50);
    assert!(result.starts_with("🎉"));
    assert!(result.ends_with("🎉"));
    assert!(result.contains("[...truncated, read test.md for full content...]"));
}

#[test]
fn build_bootstrap_context_respects_total_budget() {
    let files = vec![
        BootstrapFile {
            name: "file1.md".to_owned(),
            path: PathBuf::from("/tmp/file1.md"),
            content: Some("x".repeat(100)),
        },
        BootstrapFile {
            name: "file2.md".to_owned(),
            path: PathBuf::from("/tmp/file2.md"),
            content: Some("y".repeat(100)),
        },
    ];
    let ctx = build_bootstrap_context(files, 20_000, 50);
    assert_eq!(ctx.len(), 2);
    assert!(ctx[1].truncated);
}

#[test]
fn build_truncation_warning_lines_reports_raw_injected_and_removed_sizes() {
    let cases = [
        (
            "truncated file",
            "x".repeat(200),
            1000,
            "SOUL.md: 1000 raw -> 200 injected (~80% removed).",
        ),
        (
            "zero original length, empty content",
            String::new(),
            0,
            "SOUL.md: 0 raw -> 0 injected (~0% removed).",
        ),
        (
            "zero original length, marker content",
            "truncation marker".to_owned(),
            0,
            "SOUL.md: 0 raw -> 17 injected (~0% removed).",
        ),
    ];
    for (label, content, original_len, expected) in cases {
        let files = [BootstrapContextFile {
            label: "SOUL.md".to_owned(),
            content,
            truncated: true,
            original_len,
        }];
        let lines = build_truncation_warning_lines(&files);
        assert_eq!(lines.first().map(String::as_str), Some(expected), "{label}");
    }
}
