//! Opt-in live run of the chat beside a file: the app's own file access, a real server and a real
//! model. Build the CLI with `cargo build -p rushdino-cli` at the repository root first, then:
//! `cargo test --test file_chat_live -- --ignored --nocapture`
//! It uses the operator's ready Codex subscription and consumes quota. RushDino's home, database,
//! bots and files are temporary. With `TYPESAFE_API_KEY` set, Jev picks the bots.
use std::{
    collections::BTreeMap,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use reqwest::Method;
use rushdino_desktop::client::ApiClient;
use rushdino_desktop::models::{
    song::{Song, rhythm::DRUM_ROWS},
    spaces::{FileMessageRequest, FolderSpace, NewFileKind},
};
use serde_json::{Value, json};

#[allow(dead_code)] // This run links its own folder, to a server that answers.
#[path = "support/my_space.rs"]
mod my_space;

const SPACE: &str = FolderSpace::PERSONAL_ID;
const FILE: &str = "Rain.song";
const MESSAGE: &str = "Viết lời và giai điệu cho đoạn verse 4 ô nhịp về mưa đêm, rồi thêm một bè trống khớp với nhịp câu hát. Sửa thẳng vào bài này.";

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "uses the operator's real Codex subscription and consumes quota"]
fn bots_split_a_song_beside_its_file_via_codex_subscription() {
    my_space::in_own_home(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(split_a_song());
    });
}

async fn start() -> (Server, ApiClient) {
    let home = std::path::PathBuf::from(std::env::var_os("RUSHDINO_HOME").unwrap());
    let cli = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/debug/rushdino{}",
        std::env::consts::EXE_SUFFIX
    ));
    assert!(cli.is_file(), "build the CLI first: {}", cli.display());
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let secret = "5a".repeat(32);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        format!("host = \"127.0.0.1\"\nport = {port}\n[dreaming]\nscheduled = false\n"),
    )
    .unwrap();
    let credentials = home.join("credentials.toml");
    std::fs::write(&credentials, format!("api_secret = \"{secret}\"\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&credentials, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let server = Server(
        Command::new(cli)
            .args(["start", "--foreground"])
            .env_remove("RUSHDINO_HOST")
            .env_remove("RUSHDINO_PORT")
            .env_remove("RUSHDINO_URL")
            .env_remove("RUSH_DINO_API_SECRET")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let api = ApiClient::new(format!("http://127.0.0.1:{port}"), &secret).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while api.health().await.is_err() {
        assert!(Instant::now() < deadline, "the server did not start");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    (server, api)
}

fn seconds(since: Instant) -> String {
    format!("{:5.1}s", since.elapsed().as_secs_f32())
}

async fn split_a_song() {
    let (_server, api) = start().await;
    let models = api
        .get_json("/api/providers/cli:codex/models")
        .await
        .expect("no ready Codex subscription");
    let model = models[0]["id"].as_str().expect("Codex lists no model");
    api.send_json::<Value>(
        Method::PATCH,
        "/api/config",
        Some(&json!({"chat_model_choice": {"profile_id":"cli:codex", "model":model}})),
    )
    .await
    .unwrap();
    let mut names = BTreeMap::from([(api.get_main_agent().await.unwrap().id, "lead")]);
    for (name, role) in [
        (
            "lyrics",
            "Writes song lyrics with their melody and nothing else",
        ),
        ("drums", "Writes drum patterns and nothing else"),
        ("legal", "Reviews contracts and nothing else"),
    ] {
        let bot: Value = api
            .post_json(
                "/api/agents",
                Some(&json!({
                    "name":name, "description":role, "systemPrompt":format!("You are {name}. {role}."),
                    "inboxEnabled":true, "greet":false, "create":true
                })),
            )
            .await
            .unwrap();
        names.insert(bot["id"].as_str().unwrap().to_owned(), name);
    }
    let name = |id: &str| names.get(id).copied().unwrap_or("system").to_owned();

    api.personal_space().await.unwrap();
    api.space_new_file(SPACE, "", FILE, NewFileKind::Song)
        .await
        .unwrap();
    api.space_open_file(SPACE, FILE).await.unwrap();
    let sent = api
        .space_file_message(
            SPACE,
            FileMessageRequest {
                path: FILE.into(),
                message: MESSAGE.into(),
                parent_id: None,
            },
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
    let chat = format!("/api/groups/{}", sent["file"]["groupId"].as_str().unwrap());

    let started = Instant::now();
    let mut heard = false;
    let mut said = 0;
    let mut cursors: BTreeMap<String, String> = BTreeMap::new();
    let mut text = String::new();
    let view = loop {
        // As the open app does: this is what lets a bot's reads and saves reach the file.
        api.personal_space().await.unwrap();
        for cursor in api.space_cursors(SPACE, FILE).await.unwrap() {
            let bot = name(&cursor.bot_id);
            let at = cursor.at.map(|step| format!("{:?}", step.action));
            let now = format!(
                "{} / {}",
                cursor.area.as_deref().unwrap_or("-"),
                at.as_deref().unwrap_or("-")
            );
            if cursors.get(&bot) != Some(&now) {
                eprintln!("{} cursor of {bot}: {now}", seconds(started));
                cursors.insert(bot, now);
            }
        }
        let read = api.space_read_file(SPACE, FILE).await.unwrap();
        let read = read.file.content.unwrap_or_default();
        if read != text {
            eprintln!("{} the file is {} bytes", seconds(started), read.len());
            text = read;
        }
        let view = api.get_json(&chat).await.unwrap();
        if !heard && view["round"]["listening"] == false {
            heard = true;
            eprintln!("{} the bots are picked", seconds(started));
        }
        let messages = view["messages"].as_array().unwrap();
        for message in &messages[said.min(messages.len())..] {
            eprintln!(
                "{} {}: {}",
                seconds(started),
                name(message["author"].as_str().unwrap()),
                message["body"].as_str().unwrap()
            );
        }
        said = messages.len();
        if !matches!(view["round"]["state"].as_str(), Some("open" | "pausing")) {
            break view;
        }
        assert!(
            started.elapsed() < Duration::from_secs(900),
            "the work did not end: {view}"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let reads = api
        .get_json("/api/metrics/compare?purpose=group_hearing&groupBy=model")
        .await
        .unwrap();
    eprintln!(
        "Model {model}; Jev key set: {}; quick reads by a model: {}",
        std::env::var_os("TYPESAFE_API_KEY").is_some(),
        reads["groups"]
    );
    eprintln!("{text}");

    assert_eq!(view["round"]["state"], "done", "{view}");
    let owners: std::collections::BTreeSet<_> = view["round"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| name(part["owner"].as_str().unwrap_or_default()))
        .collect();
    assert_eq!(
        owners,
        ["drums".to_owned(), "lyrics".to_owned()].into(),
        "two roles, one part each: {view}"
    );
    assert!(
        view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|message| name(message["author"].as_str().unwrap()) != "legal"),
        "a role the message does not concern stays silent: {view}"
    );
    let song = Song::parse(&text).expect("the bots left a song the app can open");
    assert!(
        song.notes
            .iter()
            .any(|note| note.pitch.is_some() && note.syllable.is_some()),
        "no sung words"
    );
    let drums = song.tracks.iter().find(|track| track.is_drums());
    let steps = &drums.expect("no drums").extra["steps"];
    for row in DRUM_ROWS {
        let played = steps[row].as_array().map(Vec::len);
        assert_eq!(
            played,
            Some(16),
            "the app does not play this {row}: {steps}"
        );
    }
    for bot in ["lyrics", "drums"] {
        assert!(cursors.contains_key(bot), "no cursor of {bot}: {cursors:?}");
    }
}
