use super::{repository_instructions, MAX_SOURCE_BYTES};

#[test]
fn root_instructions_refuse_symlinks_invalid_text_and_partial_sources() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let path = root.path().join("AGENTS.md");
    let roots = vec![root.path().to_string_lossy().into_owned()];
    std::fs::write(
        outside.path().join("AGENTS.md"),
        "outside instruction sentinel",
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.path().join("AGENTS.md"), &path).unwrap();
    let context = repository_instructions(&roots);
    assert!(context.contains("not a symlink"));
    assert!(!context.contains("outside instruction sentinel"));

    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(repository_instructions(&roots).contains("not valid UTF-8"));

    let oversized = format!("partial sentinel{}", "x".repeat(MAX_SOURCE_BYTES));
    std::fs::write(&path, oversized).unwrap();
    let context = repository_instructions(&roots);
    assert!(context.contains("no partial instructions were loaded"));
    assert!(!context.contains("partial sentinel"));
}

#[test]
fn root_instruction_budget_and_alias_deduplication_are_enforced() {
    let roots = (0..3)
        .map(|_| tempfile::tempdir().unwrap())
        .collect::<Vec<_>>();
    for root in &roots {
        std::fs::write(root.path().join("AGENTS.md"), "x".repeat(MAX_SOURCE_BYTES)).unwrap();
    }
    let mut paths = roots
        .iter()
        .map(|root| root.path().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    paths.insert(1, paths[0].clone());
    let context = repository_instructions(&paths);
    assert_eq!(context.matches("### Instructions for").count(), 2);
    assert_eq!(context.matches(&"x".repeat(MAX_SOURCE_BYTES)).count(), 2);
    assert!(context.contains("0-byte instruction budget"));
}
