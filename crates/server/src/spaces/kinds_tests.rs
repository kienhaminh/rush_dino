use super::*;

#[test]
fn kinds_come_from_the_extension_and_canvas_folders() {
    assert_eq!(kind_of("Landing.canvas/Hero/A.svg"), FileKind::Canvas);
    assert_eq!(kind_of("Landing.canvas"), FileKind::Canvas);
    assert_eq!(kind_of(".canvas"), FileKind::Other);
    assert_eq!(kind_of("Theme.song"), FileKind::Song);
    assert_eq!(kind_of("Edit.RDVIDEO"), FileKind::Video);
    for path in ["a.mov", "a.MP4", "a.m4v", "a.webm"] {
        assert_eq!(kind_of(path), FileKind::Footage);
    }
    assert_eq!(kind_of("docs/Spec.MD"), FileKind::Doc);
    assert_eq!(kind_of("src/main.rs"), FileKind::Code);
    assert_eq!(kind_of("Dockerfile"), FileKind::Code);
    assert_eq!(kind_of("notes.txt"), FileKind::Text);
    assert_eq!(kind_of("cover.png"), FileKind::Image);
    assert_eq!(kind_of("paper.pdf"), FileKind::Pdf);
    assert_eq!(kind_of("mix.wav"), FileKind::Audio);
    assert_eq!(kind_of("LICENSE"), FileKind::Other);
    assert_eq!(
        canvas_root("a/App.canvas/Home/x.svg").as_deref(),
        Some("a/App.canvas")
    );
    assert_eq!(canvas_root("a/b.svg"), None);
}

#[test]
fn new_names_get_their_kind_extension_once() {
    assert_eq!(with_extension("Theme", NewFileKind::Song), "Theme.song");
    assert_eq!(with_extension("Film", NewFileKind::Video), "Film.rdvideo");
    assert_eq!(
        with_extension("Theme.SONG", NewFileKind::Song),
        "Theme.SONG"
    );
    assert_eq!(with_extension("Plan", NewFileKind::Doc), "Plan.md");
    assert_eq!(with_extension("App", NewFileKind::Canvas), "App.canvas");
}

#[test]
fn canvas_pages_list_root_frames_then_subfolders() {
    let root = tempfile::tempdir().unwrap();
    let canvas = root.path().join("App.canvas");
    std::fs::create_dir_all(canvas.join("Home")).unwrap();
    std::fs::create_dir_all(canvas.join("Empty")).unwrap();
    std::fs::write(canvas.join("Cover.svg"), "<svg/>").unwrap();
    std::fs::write(canvas.join("notes.txt"), "").unwrap();
    std::fs::write(canvas.join("Home/Hero.html"), "<p/>").unwrap();
    std::fs::write(canvas.join(".hidden.svg"), "").unwrap();

    let pages = canvas_pages(&canvas, "App.canvas");
    let shape: Vec<(String, Vec<String>)> = pages
        .iter()
        .map(|page| {
            (
                page.name.clone(),
                page.frames.iter().map(|f| f.path.clone()).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("Frames".to_owned(), vec!["App.canvas/Cover.svg".to_owned()]),
            (
                "Home".to_owned(),
                vec!["App.canvas/Home/Hero.html".to_owned()]
            ),
        ]
    );
    assert_eq!(pages[1].frames[0].kind, FrameKind::Html);
}

#[test]
fn video_rejects_fields_it_cannot_preserve() {
    let project = rushdino_video::Project::new("Test");
    let mut value = serde_json::to_value(project).unwrap();
    value["futureField"] = serde_json::json!(true);
    assert!(rushdino_video::Project::parse(&value.to_string()).is_err());
}
