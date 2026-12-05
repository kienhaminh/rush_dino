use super::*;

#[test]
fn lists_root_frames_then_page_folders_and_skips_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Cover.svg"), "<svg/>").unwrap();
    fs::write(root.join("DESIGN.md"), "rules").unwrap();
    fs::write(root.join(".hidden.svg"), "<svg/>").unwrap();
    fs::create_dir(root.join("Landing")).unwrap();
    fs::write(root.join("Landing/Hero B.html"), "<html/>").unwrap();
    fs::write(root.join("Landing/Hero A.svg"), "<svg/>").unwrap();
    fs::create_dir(root.join("Empty")).unwrap();
    fs::write(root.join("Empty/notes.txt"), "x").unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join(".git/x.svg"), "<svg/>").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("Landing"), root.join("Linked")).unwrap();

    let pages = list_pages(root);
    let names: Vec<_> = pages.iter().map(|page| page.name.as_str()).collect();
    assert_eq!(names, [ROOT_PAGE, "Landing"]);
    assert_eq!(pages[0].folder, "");
    assert_eq!(pages[1].folder, "Landing");
    assert_eq!(pages[0].frames[0].path, "Cover.svg");
    let landing: Vec<_> = pages[1].frames.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(landing, ["Landing/Hero A.svg", "Landing/Hero B.html"]);
    assert_eq!(pages[1].frames[1].kind, FrameKind::Html);
    assert_eq!(pages[1].frames[1].name, "Hero B");
}

#[test]
fn serves_only_listed_frames() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("Landing")).unwrap();
    fs::write(root.join("Landing/Hero.svg"), "<svg/>").unwrap();
    fs::write(root.join("secret.txt"), "x").unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("o.svg"), "<svg/>").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("o.svg"), root.join("Landing/o.svg")).unwrap();

    let (frame, full) = find_frame(root, "Landing/Hero.svg").unwrap();
    assert_eq!(frame.page, "Landing");
    assert_eq!(full, root.join("Landing").join("Hero.svg"));
    for refused in [
        "secret.txt",
        "../secret.txt",
        "Landing/../secret.txt",
        "Landing/o.svg",
        "/etc/hosts",
        "Landing//Hero.svg",
    ] {
        assert!(find_frame(root, refused).is_err(), "{refused} was served");
    }
    assert_eq!(
        read_frame_text(root, &full, "Landing/Hero.svg").unwrap(),
        "<svg/>"
    );
}

#[cfg(unix)]
#[test]
fn a_frame_swapped_for_a_link_after_listing_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("Landing")).unwrap();
    fs::write(root.join("Landing/Hero.svg"), "<svg/>").unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("Hero.svg"), "secret").unwrap();
    let (_, full) = find_frame(&root, "Landing/Hero.svg").unwrap();

    // The file itself becomes a link.
    fs::remove_file(&full).unwrap();
    std::os::unix::fs::symlink(outside.path().join("Hero.svg"), &full).unwrap();
    assert!(read_frame_text(&root, &full, "Landing/Hero.svg").is_err());

    // The page folder becomes a link.
    fs::remove_file(&full).unwrap();
    fs::remove_dir(root.join("Landing")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("Landing")).unwrap();
    assert!(read_frame_text(&root, &full, "Landing/Hero.svg").is_err());
}

#[cfg(unix)]
#[test]
fn a_hard_linked_frame_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let outside_file = outside.path().join("secret.svg");
    fs::write(&outside_file, "<svg>secret</svg>").unwrap();

    fs::create_dir(root.join("Landing")).unwrap();
    let linked = root.join("Landing/Hero.svg");
    std::fs::hard_link(&outside_file, &linked).unwrap();

    let err = read_frame_text(&root, &linked, "Landing/Hero.svg").unwrap_err();
    assert!(err.to_string().contains("hard link"), "{err}");
}
