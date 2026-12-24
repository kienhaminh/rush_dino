use super::*;
use crate::models::spaces::FolderSpace;

/// My Space of an app nothing answers: it needs no server.
struct Folder {
    api: ApiClient,
    space: String,
    root: PathBuf,
}

impl Folder {
    async fn new(key: &str) -> Self {
        let api = ApiClient::new("http://127.0.0.1:1", &key.repeat(32)).unwrap();
        let space = api.personal_space().await.unwrap().id;
        let root = api.local_space_root(&space).unwrap();
        assert_eq!(space, FolderSpace::PERSONAL_ID);
        Self { api, space, root }
    }

    /// As the server sends it.
    fn job(&self, path: &str, change: &str, more: Value) -> Job {
        let mut job = json!({
            "kind":"create","id":uuid::Uuid::new_v4(),"path":path,"localId":change,
            "size":0,"modifiedAt":"","leaseId":"lease","actor":"mira"
        });
        job.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(job).unwrap()
    }

    async fn run(&self, job: &Job) -> Result<Done, String> {
        let made = job.make(&self.api, &self.space, &self.root).await?;
        let receipt = job.receipt_path(&self.api, &self.space);
        let place = Place {
            api: &self.api,
            space: &self.space,
            root: &self.root,
            receipt: &receipt,
        };
        job.change_once(place, made)
    }

    /// Does it as if the answer was lost the first time.
    async fn run_twice(&self, job: &Job) -> Done {
        let done = self.run(job).await.unwrap();
        assert_eq!(self.run(job).await.unwrap(), done, "{}", job.local_id);
        done
    }

    async fn arrange(&self, path: &str, change: &str, to: &str) -> Result<Done, String> {
        let job = self.job(path, change, json!({"request":{"into":to}}));
        self.run(&job).await
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        let file = self.root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    fn text(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap()
    }

    fn has(&self, path: &str) -> bool {
        self.root.join(path).exists()
    }

    fn says(&self, path: &str) -> String {
        local_document::text(&self.root, path).unwrap().to_string()
    }

    async fn versions(&self, path: &str) -> Vec<SavedBy> {
        let versions = self.api.space_versions(&self.space, path).await.unwrap();
        versions.into_iter().map(|version| version.by).collect()
    }
}

// Failure cases: a bot writes a contract as Word and the file holds Markdown, or it corrects a
// number and the file is another one with none of its look.
#[tokio::test]
async fn a_word_file_is_written_from_markdown_then_edited_and_put_back() {
    let folder = Folder::new("61").await;
    let content = "# Hợp đồng\n\nGiá là **1.500.000 ₫**.\n\n- Một\n- Hai\n";
    let write = folder.job(
        "Hợp đồng.docx",
        "write:sha",
        json!({"write":{"content":content,"revision":null}}),
    );
    assert_eq!(folder.run_twice(&write).await.path, "Hợp đồng.docx");
    let first = folder.says("Hợp đồng.docx");
    assert!(first.contains("Giá là 1.500.000 ₫."), "{first}");
    assert!(!first.contains("**"), "{first}");

    let edits = json!({"edits":[{"old_text":"1.500.000","new_text":"1.500.000.000"}]});
    let edit = folder.job("Hợp đồng.docx", "edit:sha", json!({ "edit": edits }));
    folder.run_twice(&edit).await;
    let second = folder.says("Hợp đồng.docx");
    assert_eq!(second, first.replace("1.500.000", "1.500.000.000"));

    let bot = SavedBy::Bot("mira".into());
    assert_eq!(
        folder.versions("Hợp đồng.docx").await,
        [bot.clone(), bot.clone()]
    );
    let versions = folder.api.space_versions(&folder.space, "Hợp đồng.docx");
    let versions = versions.await.unwrap();
    folder
        .api
        .space_restore_version(&folder.space, "Hợp đồng.docx", &versions[1].id)
        .await
        .unwrap();
    assert_eq!(folder.says("Hợp đồng.docx"), first);
    assert_eq!(
        folder.versions("Hợp đồng.docx").await,
        [SavedBy::You, bot.clone(), bot]
    );
}

// Failure case: a bot sets a price and the total still shows what it was.
#[tokio::test]
async fn cells_of_a_workbook_change_with_what_their_formulas_give() {
    let folder = Folder::new("62").await;
    let content = "Món,Giá\nCam,1000\nTáo,2000\nTổng,=SUM(B2:B3)\n";
    let write = json!({"write":{"content":content,"revision":null}});
    folder
        .run_twice(&folder.job("Giá.xlsx", "write:sha", write))
        .await;
    assert!(folder.says("Giá.xlsx").contains("3000"));

    let cells = json!({"cells":{"cells":[
        {"cell":"B2","value":"5000"},{"cell":"Ghi chú!A1","value":"Đã sửa"}
    ]}});
    let done = folder
        .run_twice(&folder.job("Giá.xlsx", "cells:sha", cells))
        .await;
    assert!(
        done.notes.iter().any(|note| note.contains("Ghi chú")),
        "{done:?}"
    );
    let text = folder.says("Giá.xlsx");
    assert!(text.contains("7000") && text.contains("Đã sửa"), "{text}");
    assert_eq!(folder.versions("Giá.xlsx").await.len(), 2);

    // Excel has it open and would save over what the bot does.
    folder.write("~$Giá.xlsx", "");
    let cells = json!({"cells":{"cells":[{"cell":"Giá!B2","value":"6000"}]}});
    let next = folder.job("Giá.xlsx", "cells:next", cells);
    let notes = folder.run(&next).await.unwrap().notes;
    assert!(notes.iter().any(|note| note.contains("looks open")));
    let text = folder.says("Giá.xlsx");

    let wrong = json!({"cells":{"cells":[{"cell":"giá","value":"1"}]}});
    let wrong = folder.job("Giá.xlsx", "cells:other", wrong);
    assert!(folder.run(&wrong).await.is_err());
    assert_eq!(folder.says("Giá.xlsx"), text);
}

// Failure case: a formula that fills several cells gets one value, as if it were one cell, or the
// cells beside it keep what they were before the change.
#[tokio::test]
async fn cells_that_a_formula_fills_are_left_to_excel() {
    let folder = Folder::new("67").await;
    let content = "n,sorted,sum\n3,=SORT(A2:A4),=SUM(A2:A4)\n1,,\n2,,\n";
    let write = json!({"write":{"content":content,"revision":null}});
    let write = folder.job("Sorted.xlsx", "write:sha", write);
    folder.run_twice(&write).await;
    let rows = |rows: &str| folder.says("Sorted.xlsx").contains(rows);
    assert!(rows("2\t3\t1\t6\n3\t1\t2\n4\t2\t3\n"));
    let cells = json!({"cells":{"cells":[{"cell":"A3","value":"9"}]}});
    let cells = folder.job("Sorted.xlsx", "cells:sha", cells);
    let done = folder.run_twice(&cells).await;
    assert!(rows("2\t3\t=SORT(A2:A4)\t14\n3\t9\n4\t2\n"));
    assert!(done.notes[0].ends_with("until Excel opens the file: B2"));
}

// Failure cases: a retry moves the wrong file, a move writes over another file, and a page that
// was renamed has forgotten its versions and its data.
#[tokio::test]
async fn files_are_moved_copied_and_deleted_once() {
    let folder = Folder::new("63").await;
    folder.write("plan.html", "<p>one</p>");
    folder.write("plan.data.json", "{\"a\":1}");
    folder.write("Old/notes.md", "notes");
    std::fs::create_dir(folder.root.join("Site")).unwrap();
    let edits = json!({"edits":[{"old_text":"one","new_text":"two"}]});
    let edit = folder.job("plan.html", "edit:sha", json!({ "edit": edits }));
    folder.run(&edit).await.unwrap();

    let to = json!({"request":{"into":"Site/start.html"}});
    let done = folder.run_twice(&folder.job("plan.html", "move", to)).await;
    assert_eq!(done.path, "Site/start.html");
    assert!(!folder.has("plan.html") && !folder.has("plan.data.json"));
    assert!(folder.has("Site/start.data.json"));
    assert_eq!(folder.versions("Site/start.html").await.len(), 2);

    let to = json!({"request":{"into":"New"}});
    folder.run_twice(&folder.job("Old", "copy", to)).await;
    assert_eq!(folder.text("New/notes.md"), "notes");
    for change in ["move", "copy"] {
        let why = folder.arrange("Old", change, "New").await.unwrap_err();
        assert!(why.contains("exists"), "{why}");
        assert!(folder.arrange("Old", change, "No/New").await.is_err());
        assert!(folder.arrange("Gone", change, "Other").await.is_err());
        assert!(folder.arrange("Old", change, "../Other").await.is_err());
    }

    let trash = folder.job("Old", "trash", json!({}));
    assert_eq!(folder.run_twice(&trash).await.path, "Old");
    assert!(!folder.has("Old") && folder.has("New/notes.md"));
    // The same job on another entry with that name does it again: it is not the one that went.
    folder.write("Old/notes.md", "newer");
    assert_eq!(folder.run(&trash).await.unwrap().path, "Old");
    assert!(folder.has("Old/notes.md"));
    let another = folder.job("Old", "trash", json!({}));
    folder.run(&another).await.unwrap();
    assert!(!folder.has("Old"));
    let bin = std::fs::read_dir(folder.root.join(".rushdino-local-trash")).unwrap();
    assert_eq!(bin.count(), 2);
}

#[tokio::test]
async fn a_copy_with_another_ending_is_that_kind_of_file() {
    let folder = Folder::new("64").await;
    let drawing = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\">\
        <rect width=\"40\" height=\"20\" fill=\"teal\"/></svg>";
    folder.write("dot.svg", drawing);
    folder.write(
        "Report.md",
        "# Report\n\n![Dot](dot.svg)\n\n![No](no.png)\n",
    );
    folder.write("Costs.csv", "A,B\n1,=A2*2\n");
    folder.write("Notes.md", "plain");
    let done = folder.arrange("Report.md", "copy", "Report.docx").await;
    let note = "Exported without no.png, which could not be read.";
    assert_eq!(done.unwrap().notes, [note]);
    assert!(folder.says("Report.docx").contains("Report"));
    folder
        .arrange("Costs.csv", "copy", "Costs.xlsx")
        .await
        .unwrap();
    assert!(folder.says("Costs.xlsx").contains('2'));
    folder.arrange("dot.svg", "copy", "dot.png").await.unwrap();
    let png = std::fs::read(folder.root.join("dot.png")).unwrap();
    let size = image::load_from_memory(&png).unwrap();
    assert_eq!(size.width(), 2 * size.height());
    folder
        .arrange("Notes.md", "copy", "Notes.txt")
        .await
        .unwrap();
    assert_eq!(folder.text("Notes.txt"), "plain");

    let why = folder.arrange("Notes.md", "copy", "Notes.pptx").await;
    assert!(why.unwrap_err().contains(".pptx"));
    folder.write("Keys.md", "api_key=sk-live-123456789");
    let why = folder.arrange("Keys.md", "copy", "Keys.docx").await;
    assert!(why.unwrap_err().contains("credentials"));
    assert!(!folder.has("Keys.docx"));
    #[cfg(not(target_os = "macos"))]
    {
        let why = folder.arrange("Notes.md", "copy", "Notes.pdf").await;
        assert!(why.unwrap_err().contains("macOS"));
    }
}

// Failure cases: a frame that gets a better name jumps to the end of the board, or a slide to the
// end of the deck without its notes.
#[tokio::test]
async fn a_renamed_frame_keeps_its_place() {
    let folder = Folder::new("65").await;
    folder.write("App.canvas/a.html", "<p>a</p>");
    folder.write(
        "App.canvas/canvas.json",
        r#"{"frames":{"a.html":{"x":700,"y":80}}}"#,
    );
    let to = "App.canvas/Home.html";
    folder
        .arrange("App.canvas/a.html", "move", to)
        .await
        .unwrap();
    let detail = local_disk::open(&folder.root, "App.canvas").unwrap();
    assert_eq!(detail.index.places.len(), 1);
    assert_eq!(detail.index.places["Home.html"].x, 700.0);

    folder.write("Talk.slides/1.html", "<p>1</p>");
    folder.write("Talk.slides/2.html", "<p>2</p>");
    let list = r#"{"slides":[{"file":"2.html","notes":"Hi"},"1.html"]}"#;
    folder.write("Talk.slides/slides.json", list);
    let to = "Talk.slides/Start.html";
    folder
        .arrange("Talk.slides/2.html", "move", to)
        .await
        .unwrap();
    let deck = local_disk::open(&folder.root, "Talk.slides").unwrap().deck;
    let slides = deck.unwrap().slides;
    let files: Vec<_> = slides.iter().map(|slide| slide.file.as_str()).collect();
    assert_eq!(files, ["Start.html", "1.html"]);
    assert_eq!(slides[0].notes, "Hi");
}
