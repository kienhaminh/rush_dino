//! The operator uploads files of other formats into a Project's Library with
//! the text the desktop app extracted. Production `build_app_with_state`, real
//! migrations, HMAC, a recorded LLM at the HTTP seam that calls the real
//! `library_search`, `write` and `edit` tools. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/project_library_uploads/`.
//!
//! Failure modes this guards:
//! - the extracted text is not searchable, or the original's raw markup is
//!   indexed beside it;
//! - an agent writes or edits an upload or its text;
//! - a relative, missing, directory or hidden source, an original over 25 MB,
//!   empty text, text over 1 MB, or a taken name is accepted;
//! - another Project finds the upload;
//! - the upload list shows extracted text files as uploads or misses one.
use crate::support::{spec_flow::Evidence, tool_llm::ToolHarness};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

fn hit_paths(result: &str) -> Vec<String> {
    let result: Value = serde_json::from_str(result).unwrap_or_else(|_| panic!("{result}"));
    result["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["path"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploads_are_searchable_read_only_text() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let sources = tempfile::tempdir().expect("sources");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, conv_a) = h.create_project("Alpha").await;
    let (_, conv_b) = h.create_project("Beta").await;
    let route = format!("/api/projects/{a}/library/uploads");
    let uploads = home
        .path()
        .join("projects")
        .join(&a)
        .join("library/uploads");

    let report = sources.path().join("report.html");
    std::fs::write(
        &report,
        "<html><body><p class=\"zebramarkup\">Quarterly revenue grew eleven percent.</p></body></html>",
    )
    .unwrap();
    let notes = sources.path().join("notes.txt");
    std::fs::write(&notes, "Kickoff notes: the vendor is Orbitex.").unwrap();

    for (source, text) in [
        (&report, "Quarterly revenue grew eleven percent."),
        (&notes, "Kickoff notes: the vendor is Orbitex."),
    ] {
        let (status, stored) = h
            .api
            .call(
                Method::POST,
                &route,
                Some(json!({"path": source.to_str().unwrap(), "text": text})),
            )
            .await;
        evidence.record("upload", stored.clone());
        assert_eq!(status, StatusCode::OK, "{stored}");
    }
    assert!(uploads.join("report.html").is_file());
    assert_eq!(
        std::fs::read_to_string(uploads.join("report.html.txt")).unwrap(),
        "Quarterly revenue grew eleven percent."
    );
    let listed = h.api.get(&route).await;
    evidence.record("list", listed.clone());
    let mut names: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["notes.txt", "report.html"], "{listed}");

    // Only the extracted text is indexed.
    let found = h
        .tool(&conv_a, "library_search", json!({"query": "eleven"}))
        .await;
    let markup = h
        .tool(&conv_a, "library_search", json!({"query": "zebramarkup"}))
        .await;
    let vendor = h
        .tool(&conv_a, "library_search", json!({"query": "Orbitex"}))
        .await;
    evidence.record(
        "search",
        json!({"text": found, "markup": markup, "plainText": vendor}),
    );
    let found = hit_paths(&found);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with("uploads/report.html.txt"), "{found:?}");
    assert!(hit_paths(&markup).is_empty(), "{markup}");
    let vendor = hit_paths(&vendor);
    assert_eq!(vendor.len(), 1, "{vendor:?}");
    assert!(vendor[0].ends_with("uploads/notes.txt.txt"), "{vendor:?}");

    // Another Project does not see it.
    let from_b = h
        .tool(&conv_b, "library_search", json!({"query": "eleven"}))
        .await;
    evidence.record("isolation", json!(from_b));
    assert!(hit_paths(&from_b).is_empty(), "{from_b}");

    // Agents read uploads and never write them.
    let text_path = uploads.join("report.html.txt");
    let write = h
        .tool(
            &conv_a,
            "write",
            json!({"path": text_path.to_str().unwrap(), "content": "revenue fell"}),
        )
        .await;
    let edit = h
        .tool(
            &conv_a,
            "edit",
            json!({"path": text_path.to_str().unwrap(), "oldText": "grew", "newText": "fell"}),
        )
        .await;
    let create = h
        .tool(
            &conv_a,
            "write",
            json!({"path": uploads.join("forged.pdf.txt").to_str().unwrap(), "content": "x"}),
        )
        .await;
    evidence.record(
        "agent.writes",
        json!({"write": write, "edit": edit, "create": create}),
    );
    for refused in [&write, &edit, &create] {
        assert!(refused.contains("read-only"), "{refused}");
    }
    assert_eq!(
        std::fs::read_to_string(&text_path).unwrap(),
        "Quarterly revenue grew eleven percent."
    );
    assert!(!uploads.join("forged.pdf.txt").exists());

    // Refusals.
    let hidden = sources.path().join(".secret");
    std::fs::write(&hidden, "hidden").unwrap();
    let large = sources.path().join("scan.pdf");
    std::fs::File::create(&large)
        .unwrap()
        .set_len(25 * 1024 * 1024 + 1)
        .unwrap();
    let fresh = sources.path().join("fresh.rtf");
    std::fs::write(&fresh, "{\\rtf1 fresh}").unwrap();
    let missing = sources.path().join("missing.pdf");
    let long_text = "a".repeat(1024 * 1024 + 1);
    for (case, path, text, status, expected) in [
        (
            "relative",
            "report.html".to_owned(),
            "text",
            StatusCode::BAD_REQUEST,
            "absolute",
        ),
        (
            "missing",
            missing.display().to_string(),
            "text",
            StatusCode::BAD_REQUEST,
            "not readable",
        ),
        (
            "directory",
            sources.path().display().to_string(),
            "text",
            StatusCode::BAD_REQUEST,
            "not a file",
        ),
        (
            "hidden",
            hidden.display().to_string(),
            "text",
            StatusCode::BAD_REQUEST,
            "file name",
        ),
        (
            "too_large",
            large.display().to_string(),
            "text",
            StatusCode::BAD_REQUEST,
            "upload limit",
        ),
        (
            "empty_text",
            fresh.display().to_string(),
            "  \n",
            StatusCode::BAD_REQUEST,
            "OCR",
        ),
        (
            "long_text",
            fresh.display().to_string(),
            long_text.as_str(),
            StatusCode::BAD_REQUEST,
            "byte limit",
        ),
        (
            "taken",
            report.display().to_string(),
            "text",
            StatusCode::CONFLICT,
            "already exists",
        ),
    ] {
        let (got, body) = h
            .api
            .call(
                Method::POST,
                &route,
                Some(json!({"path": path, "text": text})),
            )
            .await;
        evidence.record(&format!("refused.{case}"), body.clone());
        assert_eq!(got, status, "{case}: {body}");
        assert!(body.to_string().contains(expected), "{case}: {body}");
    }
    assert!(!uploads.join("fresh.rtf").exists());
    assert!(!uploads.join("scan.pdf").exists());
    assert_eq!(
        h.api.get(&route).await["items"].as_array().map(Vec::len),
        Some(2)
    );

    evidence.write(
        "project_library_uploads",
        "project_library_uploads::uploads_are_searchable_read_only_text",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upload_text_api_is_project_scoped_confined_and_bounded() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let sources = tempfile::tempdir().expect("sources");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (a, _) = h.create_project("Alpha").await;
    let (b, _) = h.create_project("Beta").await;
    let route = format!("/api/projects/{a}/library/uploads");
    let uploads = home
        .path()
        .join("projects")
        .join(&a)
        .join("library/uploads");
    let source = sources.path().join("report.html");
    std::fs::write(&source, "original markup is not returned").unwrap();
    let extracted = "The launch date is October 20.";
    let (status, stored) = h
        .api
        .call(
            Method::POST,
            &route,
            Some(json!({"path": source.to_str().unwrap(), "text": extracted})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert!(stored["upload"].is_object(), "{stored}");

    let (status, body) = h
        .api
        .call(Method::GET, &format!("{route}/report.html/text"), None)
        .await;
    evidence.record("read.own", json!({"status": status.as_u16(), "body": body}));
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"name": "report.html", "text": extracted}));

    let (status, missing) = h
        .api
        .call(Method::GET, &format!("{route}/missing.html/text"), None)
        .await;
    evidence.record(
        "read.missing",
        json!({"status": status.as_u16(), "body": missing}),
    );
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");

    let (status, isolated) = h
        .api
        .call(
            Method::GET,
            &format!("/api/projects/{b}/library/uploads/report.html/text"),
            None,
        )
        .await;
    evidence.record(
        "read.other_project",
        json!({"status": status.as_u16(), "body": isolated}),
    );
    assert_eq!(status, StatusCode::NOT_FOUND, "{isolated}");

    let (status, unknown_project) = h
        .api
        .call(
            Method::GET,
            "/api/projects/missing-project/library/uploads/report.html/text",
            None,
        )
        .await;
    evidence.record(
        "read.unknown_project",
        json!({"status": status.as_u16(), "body": unknown_project}),
    );
    assert_eq!(status, StatusCode::NOT_FOUND, "{unknown_project}");

    for (case, encoded_name) in [
        ("traversal", "%2E%2E%2Foutside"),
        ("absolute", "%2Fetc%2Fpasswd"),
    ] {
        let (status, body) = h
            .api
            .call(Method::GET, &format!("{route}/{encoded_name}/text"), None)
            .await;
        evidence.record(
            &format!("read.{case}"),
            json!({"status": status.as_u16(), "body": body}),
        );
        assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: {body}");
    }

    let linked_source = sources.path().join("linked.pdf");
    std::fs::write(&linked_source, "pdf source").unwrap();
    let (status, stored) = h
        .api
        .call(
            Method::POST,
            &route,
            Some(json!({"path": linked_source.to_str().unwrap(), "text": "safe text"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert!(stored["upload"].is_object(), "{stored}");
    let sidecar = uploads.join("linked.pdf.txt");
    std::fs::remove_file(&sidecar).unwrap();
    let outside = sources.path().join("outside.txt");
    std::fs::write(&outside, "must not be returned").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &sidecar).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&outside, &sidecar).unwrap();
    let (status, escaped) = h
        .api
        .call(Method::GET, &format!("{route}/linked.pdf/text"), None)
        .await;
    evidence.record(
        "read.symlink_escape",
        json!({"status": status.as_u16(), "body": escaped}),
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{escaped}");

    let original_link_source = sources.path().join("linked-original.pdf");
    std::fs::write(&original_link_source, "pdf source").unwrap();
    let (status, stored) = h
        .api
        .call(
            Method::POST,
            &route,
            Some(json!({
                "path": original_link_source.to_str().unwrap(),
                "text": "safe extracted text"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    let original = uploads.join("linked-original.pdf");
    std::fs::remove_file(&original).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &original).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&outside, &original).unwrap();
    let (status, escaped_original) = h
        .api
        .call(
            Method::GET,
            &format!("{route}/linked-original.pdf/text"),
            None,
        )
        .await;
    evidence.record(
        "read.original_symlink_escape",
        json!({"status": status.as_u16(), "body": escaped_original}),
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{escaped_original}");

    for (project, file, library_symlink) in [
        ("Library link", "root-escape.pdf", true),
        ("Uploads link", "uploads-escape.pdf", false),
    ] {
        let (project_id, _) = h.create_project(project).await;
        let project_route = format!("/api/projects/{project_id}/library/uploads");
        let project_library = home
            .path()
            .join("projects")
            .join(&project_id)
            .join("library");
        let external_library = sources.path().join(format!("external-{project_id}"));
        let external_uploads = external_library.join("uploads");
        std::fs::create_dir_all(&external_uploads).unwrap();
        std::fs::write(external_uploads.join(file), "outside original").unwrap();
        std::fs::write(
            external_uploads.join(format!("{file}.txt")),
            "outside extracted text",
        )
        .unwrap();
        std::fs::create_dir_all(project_library.parent().unwrap()).unwrap();
        if library_symlink {
            if project_library.exists() {
                std::fs::remove_dir_all(&project_library).unwrap();
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(&external_library, &project_library).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&external_library, &project_library).unwrap();
        } else {
            std::fs::create_dir_all(&project_library).unwrap();
            let uploads_root = project_library.join("uploads");
            #[cfg(unix)]
            std::os::unix::fs::symlink(&external_uploads, &uploads_root).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&external_uploads, &uploads_root).unwrap();
        }
        let (status, escaped_root) = h
            .api
            .call(Method::GET, &format!("{project_route}/{file}/text"), None)
            .await;
        evidence.record(
            if library_symlink {
                "read.library_root_symlink_escape"
            } else {
                "read.uploads_root_symlink_escape"
            },
            json!({"status": status.as_u16(), "body": escaped_root}),
        );
        assert_eq!(status, StatusCode::BAD_REQUEST, "{escaped_root}");
    }

    let oversized = uploads.join("report.html.txt");
    std::fs::File::create(&oversized)
        .unwrap()
        .set_len(1024 * 1024 + 1)
        .unwrap();
    let (status, too_large) = h
        .api
        .call(Method::GET, &format!("{route}/report.html/text"), None)
        .await;
    evidence.record(
        "read.oversized",
        json!({"status": status.as_u16(), "body": too_large}),
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{too_large}");
    assert!(
        h.requests.lock().unwrap().is_empty(),
        "reading upload text must not call a model"
    );

    evidence.write(
        "project_library_upload_text",
        "project_library_uploads::upload_text_api_is_project_scoped_confined_and_bounded",
    );
}
