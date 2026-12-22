use super::*;
#[test]
fn paths_stay_inside_the_space_and_out_of_git_and_rushdino() {
    assert_eq!(clean_path(" docs/a.md ").unwrap(), "docs/a.md");
    assert_eq!(clean_path("docs/").unwrap(), "docs");
    for refused in [
        "../a.md",
        "/etc/hosts",
        "docs/../../a.md",
        "./a.md",
        ".git/config",
        "sub/.GIT/config",
        ".rushdino/trash/x",
        ".RushDino/x",
        "sub/.rushdino/x",
        "a/.RushDino/b",
        "a\\b",
        "",
    ] {
        assert!(clean_path(refused).is_err(), "{refused} was accepted");
    }
}

#[test]
fn free_name_skips_existing_entries() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(free_name(dir.path(), "note.md").unwrap(), "note.md");
    std::fs::write(dir.path().join("note.md"), "x").unwrap();
    assert_eq!(free_name(dir.path(), "note.md").unwrap(), "note 2.md");
}

#[test]
fn free_name_clamps_long_stems_and_propagates_io_errors() {
    let dir = tempfile::tempdir().unwrap();
    let long = format!("{}.txt", "a".repeat(250));
    std::fs::write(dir.path().join(&long), "x").unwrap();
    let next = free_name(dir.path(), &long).unwrap();
    assert!(next.len() <= 255, "got len {}: {next}", next.len());
    assert!(next.ends_with(" 2.txt"), "got {next}");

    // Calling free_name on a regular file (instead of a dir) returns ENOTDIR immediately.
    let not_dir = dir.path().join("file");
    std::fs::write(&not_dir, "x").unwrap();
    assert!(free_name(&not_dir, "note.md").is_err());
}
