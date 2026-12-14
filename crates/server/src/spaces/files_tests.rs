use super::*;

use std::fs;

fn kinds_by_path(tree: &Tree) -> Vec<(String, FileKind)> {
    tree.entries
        .iter()
        .map(|entry| (entry.path.clone(), entry.kind))
        .collect()
}

#[tokio::test]
async fn markdown_copy_preserves_source_and_never_overwrites_siblings() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("docs")).unwrap();
    let source = "# Ghi chú\r\nViệt Nam 🌱\n".repeat(50_000);
    assert!(source.len() > MAX_FILE_BYTES as usize);
    fs::write(root.path().join("docs/Notes.TXT"), &source).unwrap();
    fs::write(root.path().join("docs/Notes.md"), "keep").unwrap();

    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        let err = markdown_copy(root.path(), "docs/Notes.TXT")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("macOS or Linux Space server"));
        assert_eq!(
            fs::read(root.path().join("docs/Notes.md")).unwrap(),
            b"keep"
        );
        assert!(!root.path().join("docs/Notes 2.md").exists());
        return;
    }

    let (one, two) = tokio::join!(
        markdown_copy(root.path(), "docs/Notes.TXT"),
        markdown_copy(root.path(), "docs/Notes.TXT")
    );
    let mut paths = [one.unwrap(), two.unwrap()];
    paths.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(paths[0].path, "docs/Notes 2.md");
    assert_eq!(paths[1].path, "docs/Notes 3.md");
    for entry in paths {
        assert_eq!(entry.kind, FileKind::Doc);
        assert_eq!(
            fs::read(root.path().join(entry.path)).unwrap(),
            source.as_bytes()
        );
    }
    assert_eq!(
        fs::read(root.path().join("docs/Notes.TXT")).unwrap(),
        source.as_bytes()
    );
    assert_eq!(
        fs::read(root.path().join("docs/Notes.md")).unwrap(),
        b"keep"
    );
}

#[tokio::test]
async fn markdown_copy_rejects_invalid_input_without_creating_a_copy() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("bad.txt"), b"text\0binary").unwrap();
    fs::write(root.path().join("invalid.txt"), [0xff]).unwrap();
    fs::write(root.path().join("other.md"), "text").unwrap();
    fs::write(
        root.path().join("large.txt"),
        vec![b'a'; MAX_WRITE_BYTES + 1],
    )
    .unwrap();
    fs::create_dir(root.path().join("Board.canvas")).unwrap();
    fs::write(root.path().join("Board.canvas/note.txt"), "text").unwrap();
    for path in [
        "bad.txt",
        "invalid.txt",
        "other.md",
        "large.txt",
        "../bad.txt",
        "Board.canvas/note.txt",
    ] {
        assert!(
            markdown_copy(root.path(), path).await.is_err(),
            "accepted {path}"
        );
    }
    assert!(!root.path().join("bad.md").exists());
    assert!(!root.path().join("invalid.md").exists());
    assert!(!root.path().join("large.md").exists());
    assert!(!root.path().join("Board.canvas/note.md").exists());
}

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
        "a\\b",
        "",
    ] {
        assert!(clean_path(refused).is_err(), "{refused} was accepted");
    }
}

#[tokio::test]
async fn the_tree_lists_folders_files_and_canvases_as_one_entry() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    fs::create_dir_all(base.join("docs/empty")).unwrap();
    fs::write(base.join("docs/Spec.md"), "# Spec").unwrap();
    fs::create_dir_all(base.join("App.canvas/Home")).unwrap();
    fs::write(base.join("App.canvas/Home/Hero.svg"), "<svg/>").unwrap();
    fs::write(base.join("Theme.song"), "{}").unwrap();
    // An Obsidian JSON Canvas is a file named `*.canvas`, not a canvas bundle.
    fs::write(base.join("Board.canvas"), "{\"nodes\":[]}").unwrap();
    fs::create_dir_all(base.join(".rushdino/trash")).unwrap();
    fs::write(base.join(".rushdino/trash/old.md"), "").unwrap();
    fs::create_dir_all(base.join("node_modules/x")).unwrap();
    fs::write(base.join("node_modules/x/i.js"), "").unwrap();

    let managed = list_tree(base, false).await.unwrap();
    assert!(managed
        .entries
        .iter()
        .any(|e| e.path == "node_modules/x/i.js"));
    assert!(!managed
        .entries
        .iter()
        .any(|e| e.path.starts_with(".rushdino")));
    let tree = list_tree(base, true).await.unwrap();
    assert_eq!(
        kinds_by_path(&tree),
        [
            ("App.canvas".to_owned(), FileKind::Canvas),
            ("Board.canvas".to_owned(), FileKind::Other),
            ("Theme.song".to_owned(), FileKind::Song),
            ("docs".to_owned(), FileKind::Folder),
            ("docs/Spec.md".to_owned(), FileKind::Doc),
            ("docs/empty".to_owned(), FileKind::Folder),
        ]
    );
    assert_eq!(
        entry(base, "Board.canvas").await.unwrap().kind,
        FileKind::Other
    );
    assert_eq!(
        entry(base, "App.canvas").await.unwrap().kind,
        FileKind::Canvas
    );
    let docs = tree.entries.iter().find(|e| e.path == "docs").unwrap();
    assert_eq!(docs.child_count, Some(2));
    let spec = tree
        .entries
        .iter()
        .find(|e| e.path == "docs/Spec.md")
        .unwrap();
    assert_eq!(spec.size, Some(6));
    assert!(spec.modified_at.is_some());
}

#[tokio::test]
async fn new_files_folders_writes_moves_and_trash() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();

    let folder = create_folder(base, "", "Songs").await.unwrap();
    assert_eq!(
        (folder.path.as_str(), folder.kind),
        ("Songs", FileKind::Folder)
    );
    assert!(matches!(
        create_folder(base, "", "Songs").await,
        Err(AppError::Conflict(_))
    ));

    let song = create_file(base, "Songs", "Theme", NewFileKind::Song)
        .await
        .unwrap();
    assert_eq!(
        (song.path.as_str(), song.kind),
        ("Songs/Theme.song", FileKind::Song)
    );
    let text: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(base.join("Songs/Theme.song")).unwrap()).unwrap();
    assert_eq!(text["format"], "rushdino.song");
    assert_eq!(text["title"], "Theme");

    let canvas = create_file(base, "", "Landing.canvas", NewFileKind::Canvas)
        .await
        .unwrap();
    assert_eq!(
        (canvas.path.as_str(), canvas.kind),
        ("Landing.canvas", FileKind::Canvas)
    );
    let doc = create_file(base, "", "Notes", NewFileKind::Doc)
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(base.join("Notes.md")).unwrap(),
        "# Notes\n"
    );

    // A write with a stale modifiedAt is refused; one with the current one goes through.
    let read = read_file(base, &doc.path).await.unwrap();
    let written = write_file(
        base,
        "Notes.md",
        "# Notes\nmore".into(),
        read.modified_at.clone(),
        Writer::Operator,
    )
    .await
    .unwrap();
    assert_eq!(written.size, Some(12));
    assert!(matches!(
        write_file(
            base,
            "Notes.md",
            "x".into(),
            Some("2000-01-01T00:00:00.000Z".into()),
            Writer::Operator,
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    assert!(
        write_file(base, "Missing/x.md", "x".into(), None, Writer::Operator)
            .await
            .is_err()
    );

    let moved = move_entry(base, "Songs", "Music").await.unwrap();
    assert_eq!(moved.path, "Music");
    assert!(base.join("Music/Theme.song").is_file());
    assert!(move_entry(base, "Music", "Music/inside").await.is_err());
    assert!(matches!(
        move_entry(base, "Notes.md", "Music").await,
        Err(AppError::Conflict(_))
    ));

    let trashed = trash_entry(base, "Notes.md").await.unwrap();
    assert!(trashed.starts_with(".rushdino/trash/"));
    assert!(!base.join("Notes.md").exists());
    assert!(base.join(&trashed).is_file());
    let tree = list_tree(base, true).await.unwrap();
    assert!(tree
        .entries
        .iter()
        .all(|e| !e.path.starts_with(".rushdino")));
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_never_lead_reads_or_writes_out_of_the_space() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        root.path().join("secret.txt"),
    )
    .unwrap();

    assert!(read_file(root.path(), "link/secret.txt").await.is_err());
    assert!(read_file(root.path(), "secret.txt").await.is_err());
    assert!(write_file(
        root.path(),
        "link/new.txt",
        "x".into(),
        None,
        Writer::Operator
    )
    .await
    .is_err());
    assert!(write_file(
        root.path(),
        "secret.txt",
        "x".into(),
        None,
        Writer::Operator
    )
    .await
    .is_err());
    assert_eq!(
        fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
        "secret"
    );
    assert!(create_folder(root.path(), "link", "x").await.is_err());
    assert!(!outside.path().join("new.txt").exists());
}

#[tokio::test]
async fn import_copies_files_and_folders_and_renames_on_a_clash() {
    let root = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    fs::write(source.path().join("cover.png"), [0u8, 1, 2]).unwrap();
    fs::create_dir_all(source.path().join("stems/.git")).unwrap();
    fs::write(source.path().join("stems/a.wav"), "a").unwrap();
    fs::write(root.path().join("cover.png"), "old").unwrap();
    fs::write(runtime.path().join("credentials.toml"), "x").unwrap();

    let made = import(
        root.path(),
        "",
        vec![
            source
                .path()
                .join("cover.png")
                .to_string_lossy()
                .into_owned(),
            source.path().join("stems").to_string_lossy().into_owned(),
        ],
        runtime.path().to_path_buf(),
    )
    .await
    .unwrap();
    assert_eq!(made, ["cover 2.png", "stems"]);
    assert!(root.path().join("stems/a.wav").is_file());
    assert!(!root.path().join("stems/.git").exists());

    let refused = import(
        root.path(),
        "",
        vec![runtime
            .path()
            .join("credentials.toml")
            .to_string_lossy()
            .into_owned()],
        runtime.path().to_path_buf(),
    )
    .await;
    assert!(refused.is_err());
    assert!(import(
        root.path(),
        "",
        vec!["relative.txt".into()],
        runtime.path().to_path_buf()
    )
    .await
    .is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn a_hard_link_to_a_file_elsewhere_is_never_written() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("profile"), "keep").unwrap();
    fs::hard_link(outside.path().join("profile"), root.path().join("notes.md")).unwrap();
    fs::hard_link(
        outside.path().join("profile"),
        root.path().join("Theme.song"),
    )
    .unwrap();

    assert!(
        write_file(root.path(), "notes.md", "x".into(), None, Writer::Operator)
            .await
            .is_err()
    );
    assert!(write_file(
        root.path(),
        "Theme.song",
        "x".into(),
        None,
        Writer::Operator
    )
    .await
    .is_err());
    assert_eq!(
        fs::read_to_string(outside.path().join("profile")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn importing_a_folder_that_holds_the_runtime_home_leaves_it_out() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let runtime = home.path().join(".rushdino");
    fs::create_dir_all(&runtime).unwrap();
    fs::write(runtime.join("credentials.toml"), "x").unwrap();
    fs::write(home.path().join("todo.md"), "a").unwrap();

    let made = import(
        root.path(),
        "",
        vec![home.path().to_string_lossy().into_owned()],
        runtime.clone(),
    )
    .await
    .unwrap();
    let copied = root.path().join(&made[0]);
    assert!(copied.join("todo.md").is_file());
    assert!(!copied.join(".rushdino").exists());
}

#[tokio::test]
async fn a_bot_replaces_a_file_only_after_reading_it_whole() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    fs::write(base.join("notes.md"), "operator text").unwrap();

    // A new file needs no read.
    write_file(base, "new.md", "x".into(), None, Writer::Bot)
        .await
        .unwrap();
    // An existing one needs the modifiedAt of a read.
    assert!(matches!(
        write_file(base, "notes.md", "bot text".into(), None, Writer::Bot).await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(
        fs::read_to_string(base.join("notes.md")).unwrap(),
        "operator text"
    );
    let read = read_file(base, "notes.md").await.unwrap();
    write_file(
        base,
        "notes.md",
        "bot text".into(),
        read.modified_at,
        Writer::Bot,
    )
    .await
    .unwrap();
    assert_eq!(
        fs::read_to_string(base.join("notes.md")).unwrap(),
        "bot text"
    );

    // A file a read cuts short is never rewritten from that read.
    let big = "a".repeat(MAX_FILE_BYTES as usize + 10);
    fs::write(base.join("big.txt"), &big).unwrap();
    let read = read_file(base, "big.txt").await.unwrap();
    assert!(read.truncated);
    let cut = read.content.clone().unwrap();
    assert!(
        write_file(base, "big.txt", cut, read.modified_at, Writer::Bot)
            .await
            .is_err()
    );
    assert_eq!(
        fs::metadata(base.join("big.txt")).unwrap().len(),
        big.len() as u64
    );
}

#[tokio::test]
async fn canvas_frame_creation_is_exclusive_and_uses_readable_revision() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("App.canvas/Home")).unwrap();
    let (first, second) = tokio::join!(
        create_file(
            root.path(),
            "App.canvas/Home",
            "Hero",
            NewFileKind::SvgFrame
        ),
        create_file(
            root.path(),
            "App.canvas/Home",
            "Hero.svg",
            NewFileKind::SvgFrame
        ),
    );
    assert!(matches!(
        (&first, &second),
        (Ok(_), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(_))
    ));
    let created = first.or(second).unwrap();
    let read = read_file(root.path(), &created.path).await.unwrap();
    assert_eq!(created.modified_at, read.modified_at);
    let text = read.content.unwrap();
    assert!(text.contains("viewBox=\"0 0 960 640\""));
    let pages = super::kinds::canvas_pages(&root.path().join("App.canvas"), "App.canvas");
    assert_eq!(pages[0].frames[0].modified_at, read.modified_at);
    assert!(matches!(
        create_file(root.path(), "", "Hero", NewFileKind::SvgFrame).await,
        Err(AppError::Validation(_))
    ));
    assert_eq!(
        fs::read_to_string(root.path().join(&created.path)).unwrap(),
        text
    );
}

#[tokio::test]
async fn canvas_frame_concurrent_edits_and_deletion_detect_conflicts() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("App.canvas")).unwrap();
    let created = create_file(root.path(), "App.canvas", "Hero", NewFileKind::SvgFrame)
        .await
        .unwrap();
    let (operator, bot) = tokio::join!(
        write_file(
            root.path(),
            &created.path,
            "operator".into(),
            created.modified_at.clone(),
            Writer::Operator
        ),
        write_file(
            root.path(),
            &created.path,
            "bot".into(),
            created.modified_at,
            Writer::Bot
        ),
    );
    assert!(matches!(
        (&operator, &bot),
        (Ok(_), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(_))
    ));
    let read = read_file(root.path(), &created.path).await.unwrap();
    assert_eq!(
        read.content.as_deref(),
        Some(if operator.is_ok() { "operator" } else { "bot" })
    );
    fs::remove_file(root.path().join(&created.path)).unwrap();
    assert!(matches!(
        write_file(
            root.path(),
            &created.path,
            "stale".into(),
            read.modified_at,
            Writer::Bot
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    assert!(!root.path().join(&created.path).exists());
}

#[tokio::test]
async fn a_song_removed_after_read_is_not_recreated_by_a_stale_save() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Theme.song");
    fs::write(&path, "original").unwrap();
    let read = read_file(root.path(), "Theme.song").await.unwrap();
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        write_file(
            root.path(),
            "Theme.song",
            "stale".into(),
            read.modified_at,
            Writer::Bot
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    assert!(!path.exists());
}

#[tokio::test]
async fn concurrent_song_saves_do_not_overwrite_one_another() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Theme.song");
    fs::write(&path, "original").unwrap();
    let version = read_file(root.path(), "Theme.song")
        .await
        .unwrap()
        .modified_at;
    let (operator, bot) = tokio::join!(
        write_file(
            root.path(),
            "Theme.song",
            "operator".into(),
            version.clone(),
            Writer::Operator
        ),
        write_file(
            root.path(),
            "Theme.song",
            "bot".into(),
            version,
            Writer::Bot
        ),
    );
    assert!(matches!(
        (&operator, &bot),
        (Ok(_), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(_))
    ));
    let content = fs::read_to_string(path).unwrap();
    assert_eq!(content, if operator.is_ok() { "operator" } else { "bot" });
}

#[tokio::test]
async fn each_song_save_returns_the_revision_of_its_own_content() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Theme.song");
    fs::write(&path, "original").unwrap();
    let initial = read_file(root.path(), "Theme.song").await.unwrap();
    let first = write_file(
        root.path(),
        "Theme.song",
        "first".into(),
        initial.modified_at,
        Writer::Operator,
    )
    .await
    .unwrap();
    let second = write_file(
        root.path(),
        "Theme.song",
        "second edit".into(),
        first.modified_at.clone(),
        Writer::Bot,
    )
    .await
    .unwrap();
    let current = read_file(root.path(), "Theme.song").await.unwrap();
    assert_eq!(first.size, Some(5));
    assert_eq!(second.size, Some(11));
    assert_ne!(first.modified_at, second.modified_at);
    assert_eq!(second.modified_at, current.modified_at);
    assert!(matches!(
        write_file(
            root.path(),
            "Theme.song",
            "stale".into(),
            first.modified_at,
            Writer::Operator
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(current.content.as_deref(), Some("second edit"));
}

#[tokio::test]
async fn moves_never_replace_and_trash_stays_inside_and_out_of_git() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    fs::write(base.join("a.md"), "a").unwrap();
    fs::write(base.join("b.md"), "b").unwrap();
    assert!(matches!(
        move_entry(base, "a.md", "b.md").await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(base.join("b.md")).unwrap(), "b");

    // Two items of the same name trashed back to back both survive.
    let first = trash_entry(base, "a.md").await.unwrap();
    fs::write(base.join("a.md"), "a2").unwrap();
    let second = trash_entry(base, "a.md").await.unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read_to_string(base.join(&first)).unwrap(), "a");
    assert_eq!(fs::read_to_string(base.join(&second)).unwrap(), "a2");
    assert_eq!(
        fs::read_to_string(base.join(".rushdino/.gitignore")).unwrap(),
        "*\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn trash_never_follows_a_linked_trash_folder() {
    let root = tempfile::tempdir().unwrap();
    let outside_dir = tempfile::tempdir().unwrap();
    let base = root.path();
    fs::write(base.join("a.md"), "a").unwrap();
    fs::create_dir(base.join(".rushdino")).unwrap();
    std::os::unix::fs::symlink(outside_dir.path(), base.join(".rushdino/trash")).unwrap();
    assert!(trash_entry(base, "a.md").await.is_err());
    assert!(base.join("a.md").is_file());
    assert_eq!(fs::read_dir(outside_dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn video_saves_validate_revision_and_preserve_the_existing_project() {
    let root = tempfile::tempdir().unwrap();
    create_file(root.path(), "", "Film", NewFileKind::Video)
        .await
        .unwrap();
    let original = read_file(root.path(), "Film.rdvideo").await.unwrap();
    let content = original.content.clone().unwrap();
    assert!(rushdino_video::Project::parse(&content).is_ok());
    assert!(write_file(
        root.path(),
        "Film.rdvideo",
        content.clone(),
        None,
        Writer::Operator
    )
    .await
    .is_err());
    assert!(write_file(
        root.path(),
        "Film.rdvideo",
        "{}".into(),
        original.modified_at.clone(),
        Writer::Operator
    )
    .await
    .is_err());
    assert!(write_file(
        root.path(),
        "Film.rdvideo",
        content.clone(),
        original.modified_at.clone(),
        Writer::Bot
    )
    .await
    .is_err());
    assert_eq!(
        fs::read_to_string(root.path().join("Film.rdvideo")).unwrap(),
        content
    );
    let mut project = rushdino_video::Project::parse(&content).unwrap();
    project.title = "Changed".into();
    let next = serde_json::to_string(&project).unwrap();
    write_file(
        root.path(),
        "Film.rdvideo",
        next.clone(),
        original.modified_at.clone(),
        Writer::Operator,
    )
    .await
    .unwrap();
    assert!(write_file(
        root.path(),
        "Film.rdvideo",
        content,
        original.modified_at,
        Writer::Operator
    )
    .await
    .is_err());
    assert_eq!(
        fs::read_to_string(root.path().join("Film.rdvideo")).unwrap(),
        next
    );
    fs::write(
        root.path().join("Film.rdvideo"),
        vec![b'x'; MAX_FILE_BYTES as usize + 1],
    )
    .unwrap();
    let read = read_file(root.path(), "Film.rdvideo").await.unwrap();
    assert!(read.truncated);
    assert!(write_file(
        root.path(),
        "Film.rdvideo",
        next,
        read.modified_at,
        Writer::Operator
    )
    .await
    .is_err());
}
