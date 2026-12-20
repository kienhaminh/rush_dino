use std::{fs, io::Write};

use tempfile::NamedTempFile;

use serde_json::json;

use super::*;
use crate::tool_contract::Tool;

fn make_tool(home_dir: PathBuf) -> FileReadTool {
    FileReadTool::new(home_dir, Arc::default())
}

#[tokio::test]
async fn sensitive_files_are_denied_for_absolute_and_relative_paths() {
    let home_dir = tempfile::tempdir().unwrap();
    // Create the file so the path exists (denial should happen before open).
    let creds_path = home_dir.path().join("credentials.toml");
    fs::write(&creds_path, "tinyfish_api_key = \"sk-secret\"").unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": creds_path.to_str().unwrap()}))
        .await;

    assert!(result.is_err(), "credentials.toml must be denied");
    assert!(result.unwrap_err().to_string().contains("Access denied"));

    let home_dir = tempfile::tempdir().unwrap();
    fs::write(home_dir.path().join("credentials.toml"), "secret = \"x\"").unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool.execute(json!({"path": "credentials.toml"})).await;

    assert!(
        result.is_err(),
        "credentials.toml must be denied via relative path"
    );
    assert!(result.unwrap_err().to_string().contains("Access denied"));

    let home_dir = tempfile::tempdir().unwrap();
    let env_path = home_dir.path().join(".env");
    fs::write(&env_path, "SECRET=value").unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": env_path.to_str().unwrap()}))
        .await;

    assert!(result.is_err(), ".env must be denied");
    assert!(result.unwrap_err().to_string().contains("Access denied"));
}

#[tokio::test]
async fn an_env_template_is_readable_but_a_real_env_file_is_not() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".env.example"), "API_KEY=\nPORT=3000\n").unwrap();
    fs::write(dir.path().join(".env.local"), "API_KEY=sk-real\n").unwrap();
    let tool = make_tool(dir.path().to_path_buf());

    let template = dir.path().join(".env.example");
    let text = tool
        .execute(json!({"path": template.to_str().unwrap()}))
        .await
        .expect(".env.example is a template, not a secret");
    assert!(text.contains("PORT=3000"), "{text}");

    let real = dir.path().join(".env.local");
    let error = tool
        .execute(json!({"path": real.to_str().unwrap()}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("Access denied"), "{error}");
}

#[tokio::test]
async fn missing_project_file_reports_not_found() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("work/project")).unwrap();
    let err = make_tool(home.path().to_owned())
        .execute(json!({"path":"project/missing.md"}))
        .await
        .unwrap_err();
    assert!(err
        .to_string()
        .contains("File not found: project/missing.md"));
}

#[tokio::test]
async fn relative_traversal_is_rejected() {
    let home = tempfile::tempdir().unwrap();
    let tool = FileReadTool::new(home.path().to_path_buf(), Arc::default());

    let result = tool
        .execute(serde_json::json!({ "path": "../../../etc/passwd" }))
        .await;
    assert!(result.is_err(), "path traversal should be rejected");
}

#[tokio::test]
async fn offset_and_limit_plans() {
    let mut tmp = NamedTempFile::new().expect("create temp file");
    write!(tmp, "a\nb\nc\nd\ne").unwrap();

    let home_dir = tempfile::tempdir().unwrap();
    let tool = make_tool(home_dir.path().to_path_buf());
    let abs_path = tmp.path().to_str().unwrap().to_owned();

    let result = tool
        .execute(json!({"path": abs_path, "offset": 1, "limit": 2}))
        .await
        .unwrap();

    assert!(result.contains("2\tb"));
    assert!(result.contains("3\tc"));
    assert!(!result.contains("1\ta"));
    assert!(!result.contains("4\td"));
    assert!(result.contains("[lines 2-3 of 5 total; continue with offset 3]"));
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_to_credentials_toml_is_denied() {
    let home_dir = tempfile::tempdir().unwrap();
    let creds = home_dir.path().join("credentials.toml");
    fs::write(&creds, "api_key = 'secret'").unwrap();
    let workspace = home_dir.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let link = workspace.join("innocent.txt");
    std::os::unix::fs::symlink(&creds, &link).unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": "workspace/innocent.txt"}))
        .await;
    assert!(
        result.is_err(),
        "symlink to credentials.toml must be denied"
    );
    assert!(result.unwrap_err().to_string().contains("Access denied"));
}

#[tokio::test]
async fn remote_client_read_allows_main_and_teammates_but_blocks_channels() {
    use std::{sync::Mutex, time::Duration};

    use crate::{
        caller::Turn,
        client_gateway::{ClientGateway, RemoteClientTool},
        tool_contract::ToolContext,
    };
    use rushdino_client_rpc::RemoteToolSpec;

    struct MockGateway(Mutex<Vec<serde_json::Value>>);

    #[async_trait::async_trait]
    impl ClientGateway for MockGateway {
        async fn invoke_tool(
            &self,
            _client_id: &str,
            _tool_name: &str,
            arguments: serde_json::Value,
            _timeout: Option<Duration>,
        ) -> rushdino_common::Result<serde_json::Value> {
            self.0.lock().unwrap().push(arguments);
            Ok(json!("1\thello from desktop\n"))
        }
    }

    let gateway = Arc::new(MockGateway(Mutex::new(Vec::new())));
    let tool = RemoteClientTool::new(
        "desktop-1",
        RemoteToolSpec {
            name: "read".into(),
            description: "Read local file".into(),
            parameters: json!({"type": "object"}),
            category: Some("files".into()),
            concurrency_safe: true,
            timeout_secs: Some(30),
        },
        gateway.clone(),
    );

    let main_ctx = ToolContext {
        turn: Turn::Main,
        delegation_depth: 0,
        ..Default::default()
    };
    let teammate_ctx = ToolContext {
        turn: Turn::Agent,
        delegation_depth: 1,
        actor_id: "pm".into(),
        ..Default::default()
    };

    for ctx in [&main_ctx, &teammate_ctx] {
        let out = tool
            .execute_with_context(ctx, json!({"path": "~/Code/RushDino/README.md"}))
            .await
            .unwrap();
        assert_eq!(out, "1\thello from desktop\n");
    }
    assert_eq!(gateway.0.lock().unwrap().len(), 2);

    for channel_ctx in [
        ToolContext {
            channel_group: true,
            ..Default::default()
        },
        ToolContext {
            channel_receipt_id: Some("receipt-1".into()),
            ..Default::default()
        },
        ToolContext {
            telegram_card_dm_id: Some("dm-1".into()),
            ..Default::default()
        },
    ] {
        let err = tool
            .execute_with_context(&channel_ctx, json!({"path": "~/Code/RushDino/README.md"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("external channels"), "{err}");
    }
}

#[tokio::test]
async fn reads_extracted_text_from_pdf_and_office_and_hints_view_image_for_png() {
    use zip::write::SimpleFileOptions;

    fn write_zip(path: &Path, parts: &[(&str, &str)]) {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            for (name, body) in parts {
                zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        fs::write(path, buf.into_inner()).unwrap();
    }

    let home = tempfile::tempdir().unwrap();
    let work = home.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let tool = make_tool(home.path().to_owned());

    write_zip(
        &work.join("note.docx"),
        &[(
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Docx body line</w:t></w:r></w:p></w:body></w:document>"#,
        )],
    );
    let docx_out = tool.execute(json!({"path": "note.docx"})).await.unwrap();
    assert!(docx_out.contains("[Extracted from DOCX]"), "{docx_out}");
    assert!(docx_out.contains("Docx body line"), "{docx_out}");

    write_zip(
        &work.join("sheet.xlsx"),
        &[(
            "xl/worksheets/sheet1.xml",
            r#"<worksheet><row><c t="inlineStr"><is><t>CellA</t></is></c><c><v>99</v></c></row></worksheet>"#,
        )],
    );
    let xlsx_out = tool.execute(json!({"path": "sheet.xlsx"})).await.unwrap();
    assert!(xlsx_out.contains("[Extracted from XLSX]"), "{xlsx_out}");
    assert!(xlsx_out.contains("CellA\t99"), "{xlsx_out}");

    write_zip(
        &work.join("deck.pptx"),
        &[(
            "ppt/slides/slide1.xml",
            r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Slide title</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
        )],
    );
    let pptx_out = tool.execute(json!({"path": "deck.pptx"})).await.unwrap();
    assert!(pptx_out.contains("[Extracted from PPTX]"), "{pptx_out}");
    assert!(pptx_out.contains("Slide title"), "{pptx_out}");

    let pdf_path = work.join("doc.pdf");
    let stream = "BT /F1 12 Tf 72 720 Td (Hello from PDF) Tj ET";
    let objs = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_owned(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_owned(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /MediaBox [0 0 612 792] /Contents 5 0 R >>\nendobj\n".to_owned(),
        "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_owned(),
        format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
            stream.len()
        ),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for obj in &objs {
        offsets.push(pdf.len());
        pdf.extend_from_slice(obj.as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in &offsets[1..] {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    fs::write(&pdf_path, pdf).unwrap();
    let pdf_out = tool.execute(json!({"path": "doc.pdf"})).await.unwrap();
    assert!(pdf_out.contains("[Extracted from PDF"), "{pdf_out}");
    assert!(pdf_out.contains("Hello from PDF"), "{pdf_out}");

    fs::write(work.join("pic.png"), b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
    let png_err = tool
        .execute(json!({"path": "pic.png"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(png_err.contains("view_image"), "{png_err}");

    fs::write(work.join("blob.bin"), [0u8, 1, 2, 255, 42]).unwrap();
    let bin_err = tool
        .execute(json!({"path": "blob.bin"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(bin_err.contains("bash"), "{bin_err}");
}
