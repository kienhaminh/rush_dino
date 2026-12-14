//! A desktop on another machine sends files in signed pieces and downloads Space files as they
//! are (docs/features/desktop-app.md, Working with a server elsewhere).
//!
//! Failure modes this guards:
//! - a chat attachment lands outside the bots' work folder, or overwrites an earlier one;
//! - an upload path climbs out of its target with `..`;
//! - a resent piece is written twice, or a piece at the wrong offset is accepted;
//! - an upload is put in place before every piece arrived;
//! - Space uploads are staged on the backend.
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use super::pairing::serve_home;
use crate::support::signed::{path_of, Signed};

async fn put_piece(
    api: &Signed,
    id: &str,
    index: usize,
    offset: u64,
    bytes: &[u8],
) -> (StatusCode, Value) {
    let url = format!("{}/api/uploads/{id}/files/{index}/{offset}", api.base);
    let response = reqwest::Client::new()
        .put(&url)
        .header(
            "authorization",
            api.authorization("PUT", &path_of(&url), bytes),
        )
        .header("content-type", "application/octet-stream")
        .body(bytes.to_vec())
        .send()
        .await
        .expect("piece");
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn send_all(api: &Signed, id: &str, index: usize, bytes: &[u8], chunk: usize) {
    for (n, piece) in bytes.chunks(chunk).enumerate() {
        let (status, body) = put_piece(api, id, index, (n * chunk) as u64, piece).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

#[tokio::test]
async fn chat_attachments_arrive_in_pieces_in_the_work_folder() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let api = Signed::new(server.base.clone(), &secret);
    let photo: Vec<u8> = (0..2_500_000u32).map(|n| (n % 251) as u8).collect();

    let (status, started) = api
        .call(
            Method::POST,
            "/api/uploads",
            Some(json!({
                "files": [
                    {"path": "notes/a.txt", "size": 5},
                    {"path": "photo.bin", "size": photo.len()},
                    {"path": "notes/blank.txt", "size": 0},
                ],
                "folders": ["notes/empty"],
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let id = started["id"].as_str().unwrap().to_owned();
    let chunk = started["chunkBytes"].as_u64().unwrap() as usize;
    assert!(
        chunk <= 2 * 1024 * 1024 - 1024,
        "a piece fits the signed-body cap"
    );

    send_all(&api, &id, 0, b"hello", chunk).await;
    // Not every piece arrived yet: nothing is put in place.
    let (status, early) = api
        .call(Method::POST, &format!("/api/uploads/{id}/finish"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{early}");

    let (first, rest) = photo.split_at(chunk);
    let (status, _) = put_piece(&api, &id, 1, 0, first).await;
    assert_eq!(status, StatusCode::OK);
    // A resent piece is taken once; a piece past the end of what arrived is refused.
    let (status, again) = put_piece(&api, &id, 1, 0, first).await;
    assert_eq!(
        (status, again["written"].as_u64()),
        (StatusCode::OK, Some(chunk as u64))
    );
    let (status, _) = put_piece(&api, &id, 1, (chunk * 2) as u64, &rest[chunk..]).await;
    assert_eq!(status, StatusCode::CONFLICT);
    for (n, piece) in rest.chunks(chunk).enumerate() {
        let (status, body) = put_piece(&api, &id, 1, (chunk * (n + 1)) as u64, piece).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let finished = api
        .post(&format!("/api/uploads/{id}/finish"), json!(null))
        .await;
    // The server answers under its runtime home as configured; on macOS that is the `/var/…`
    // temp path, not its `/private/var/…` target.
    let work = home.path().join("work/uploads");
    let paths: Vec<String> = serde_json::from_value(finished["paths"].clone()).unwrap();
    assert_eq!(
        paths,
        vec![
            work.join("notes").to_string_lossy().into_owned(),
            work.join("photo.bin").to_string_lossy().into_owned(),
        ]
    );
    assert_eq!(std::fs::read(work.join("notes/a.txt")).unwrap(), b"hello");
    assert_eq!(std::fs::read(work.join("photo.bin")).unwrap(), photo);
    assert!(work.join("notes/empty").is_dir());
    assert_eq!(std::fs::read(work.join("notes/blank.txt")).unwrap(), b"");
    // The upload is over; its pieces are gone.
    let (status, _) = put_piece(&api, &id, 0, 0, b"hello").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let staging = home.path().join("upload-staging");
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);

    // The same name again keeps the first file.
    let started = api
        .post(
            "/api/uploads",
            json!({"files": [{"path": "photo.bin", "size": 3}]}),
        )
        .await;
    let id = started["id"].as_str().unwrap();
    send_all(&api, id, 0, b"new", chunk).await;
    let finished = api
        .post(&format!("/api/uploads/{id}/finish"), json!(null))
        .await;
    assert_eq!(
        finished["paths"][0],
        work.join("photo 2.bin").to_string_lossy().as_ref()
    );
    assert_eq!(std::fs::read(work.join("photo.bin")).unwrap(), photo);
}

#[tokio::test]
async fn upload_paths_stay_inside_their_target() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let api = Signed::new(server.base.clone(), &secret);
    for bad in [
        "../escape.txt",
        "/etc/passwd",
        "a/../../b",
        "",
        ".git/config",
    ] {
        let (status, body) = api
            .call(
                Method::POST,
                "/api/uploads",
                Some(json!({"files": [{"path": bad, "size": 1}]})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
    // A file named where another file needs a folder.
    let (status, _) = api
        .call(
            Method::POST,
            "/api/uploads",
            Some(json!({"files": [{"path": "a", "size": 1}, {"path": "a/b", "size": 1}]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // More bytes than announced.
    let started = api
        .post("/api/uploads", json!({"files": [{"path": "x", "size": 2}]}))
        .await;
    let id = started["id"].as_str().unwrap();
    let (status, _) = put_piece(&api, id, 0, 0, b"abc").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = api
        .call(Method::DELETE, &format!("/api/uploads/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    // Pieces need a signature like every other route.
    let response = reqwest::Client::new()
        .put(format!("{}/api/uploads/{id}/files/0/0", api.base))
        .body("ab")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn space_upload_is_refused_before_staging() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let api = Signed::new(server.base.clone(), &secret);
    let id = crate::personal_space::local_space(&api, &[]).await;
    let (status, _) = api
        .call(
            Method::POST,
            "/api/uploads",
            Some(json!({
                "spaceId":id,"files":[{"path":"clip.mov","size":5}]
            })),
        )
        .await;
    assert!(status.is_client_error());
    assert!(!home.path().join("space-files").exists());
}
