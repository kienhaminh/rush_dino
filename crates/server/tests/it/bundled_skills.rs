//! The bundled skills are installed from the binary in the Agent Skills format.
//! Production `build_app_with_state` restarted on one home, real migrations,
//! HMAC, a recorded LLM at the HTTP seam. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/bundled_skills/`.
//!
//! Failure modes this guards:
//! - a bundled skill is missing on disk, from `/api/skills`, or from
//!   search, or breaks the Agent Skills format;
//! - a skill in the pre-standard format is dropped instead of migrated, loses
//!   its tools or metadata, or a migrated pristine bundled file stops being
//!   updatable;
//! - a skill whose name does not match its folder is loaded;
//! - a restart overwrites an operator's edit, or does not restore a deleted file;
//! - Main's frozen prompt gains a stale skill index;
//! - a built-in skill can be overwritten through the API.
use std::collections::BTreeSet;

use crate::support::tool_llm::ToolHarness;

use reqwest::{Method, StatusCode};
use rushdino_common::{skill_format, skills};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const BUNDLED_SKILLS: [&str; 3] = ["interactive-ui", "manage-bots", "skill-creator"];

async fn install_packs(h: &ToolHarness) {
    for id in ["design-studio", "web-platform"] {
        let (status, body) = h
            .api
            .call(
                Method::POST,
                "/api/plugins/install",
                Some(json!({"id": id})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
}

#[tokio::test]
async fn disabling_a_pack_returns_only_that_pack_and_preserves_its_peer() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    install_packs(&h).await;

    let (status, updated) = h
        .api
        .call(
            Method::PATCH,
            "/api/plugins/web-platform",
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["id"], "web-platform");
    assert_eq!(updated["enabled"], false);
    let listed = h.api.get("/api/plugins").await;
    let items = listed["items"].as_array().unwrap();
    assert!(items.contains(&updated));
    assert!(items
        .iter()
        .any(|p| p["id"] == "design-studio" && p["enabled"] == true));
    h.stop().await;
}

#[tokio::test]
async fn specialist_can_find_a_pack_and_read_its_local_reference() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    install_packs(&h).await;
    for (query, name, resource) in [
        ("video editing", "video-editing", "references/editing.md"),
        (
            "frontend composition",
            "frontend-design",
            "references/studio.md",
        ),
        (
            "tooltip timing gestures",
            "emil-design-eng",
            "references/interactions.md",
        ),
        (
            "container queries",
            "modern-web-guidance",
            "guides/size-aware-styling.md",
        ),
    ] {
        let results = h
            .steps(
                "desktop",
                vec![
                    vec![(
                        "skills",
                        json!({"action":"search","query":query, "limit":1}),
                    )],
                    vec![("skills", json!({"action":"load","name":name}))],
                ],
            )
            .await;
        let found: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
        assert_eq!(found["skills"][0]["name"], name, "{query}");
        let skill: Value = serde_json::from_str(results[1]["content"].as_str().unwrap()).unwrap();
        let body = skill["instructions"].as_str().unwrap();
        assert!(body.contains(resource));
        let dir = std::path::Path::new(skill["path"].as_str().unwrap())
            .parent()
            .unwrap();
        {
            assert!(
                dir.starts_with(home.path().join("builtin-plugins").canonicalize().unwrap()),
                "expected the installed plugin's skill, got {}",
                dir.display()
            );
        }
        let path = dir.join(resource);
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|err| {
            panic!(
                "skill {name} references {} in test home {}: {err}",
                path.display(),
                home.path().display()
            )
        });
        let read = h
            .tool("desktop", "read", json!({"path":path,"limit":4}))
            .await;
        assert!(
            read.contains(expected.lines().next().unwrap()),
            "{name}: {read}"
        );
        assert!(!body.contains(expected.lines().next().unwrap()));
    }
    h.stop().await;
}
const LEGACY: &str = "---\nname: release-notes\ndescription: Write release notes from merged changes.\n\
tools: read, grep\ncategory: writing\ntags: release, notes\n---\n\n# Release notes\n\nList the changes.\n";

struct Evidence(Vec<Value>);

impl Evidence {
    fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }
}

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn turn_context(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

async fn system_prompt(h: &ToolHarness, conversation: &str) -> String {
    let (_, request) = h
        .tool_request(
            conversation,
            "skills",
            json!({"action":"search","query": "glossary"}),
        )
        .await;
    turn_context(&request)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bundled_skills_install_and_survive_restarts() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let skills_dir = home.path().join("skills");

    // An operator's skill and a synced bundled skill, both pre-standard, and a
    // skill whose name does not match its folder.
    for (dir, content) in [
        ("release-notes", LEGACY.to_owned()),
        (
            "rushdino-cli",
            LEGACY.replace("release-notes", "rushdino-cli"),
        ),
        (
            "broken",
            "---\nname: not-broken\ndescription: Mismatched.\n---\n\nBody.\n".to_owned(),
        ),
    ] {
        std::fs::create_dir_all(skills_dir.join(dir)).unwrap();
        std::fs::write(skills_dir.join(dir).join("SKILL.md"), content).unwrap();
    }
    let legacy_cli = LEGACY.replace("release-notes", "rushdino-cli");
    std::fs::write(
        skills_dir.join(".bundled_manifest.json"),
        json!({"version": "0.0.0", "files": {"rushdino-cli/SKILL.md": sha(&legacy_cli)}})
            .to_string(),
    )
    .unwrap();

    let h = ToolHarness::start(home.path(), |_| {}).await;

    // Every installed skill is in the standard format and named after its folder.
    let mut installed = BTreeSet::new();
    for entry in std::fs::read_dir(&skills_dir).unwrap() {
        let path = entry.unwrap().path();
        let Ok(content) = std::fs::read_to_string(path.join("SKILL.md")) else {
            continue;
        };
        let dir = path.file_name().unwrap().to_string_lossy().into_owned();
        match skill_format::parse_installed(&dir, &content) {
            Ok(_) => {
                installed.insert(dir);
            }
            Err(error) => {
                assert_eq!(dir, "broken", "{dir}: {error}");
                evidence.record("invalid.broken", json!(error.to_string()));
            }
        }
    }
    for skill in BUNDLED_SKILLS {
        assert!(installed.contains(skill), "{skill} not installed");
    }
    let catalog_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../catalog/skills");
    for path in skills::BUNDLED_SKILL_PATHS {
        let expected = std::fs::read_to_string(catalog_dir.join(path)).unwrap();
        assert_eq!(
            std::fs::read_to_string(skills_dir.join(path)).unwrap(),
            expected,
            "{path}"
        );
    }
    assert!(!skills_dir.join("NOTICE.md").exists());

    let migrated = std::fs::read_to_string(skills_dir.join("release-notes/SKILL.md")).unwrap();
    evidence.record("migrated.release-notes", json!(migrated));
    let document = skill_format::parse_installed("release-notes", &migrated).unwrap();
    assert_eq!(
        document.frontmatter.allowed_tools.as_deref(),
        Some("read grep")
    );
    assert_eq!(document.frontmatter.metadata["category"], "writing");
    assert_eq!(document.frontmatter.metadata["tags"], "release, notes");
    assert!(document.body.starts_with("# Release notes"));
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(skills_dir.join(".bundled_manifest.json")).unwrap(),
    )
    .unwrap();
    let cli = std::fs::read_to_string(skills_dir.join("rushdino-cli/SKILL.md")).unwrap();
    assert_eq!(
        manifest["files"]["rushdino-cli/SKILL.md"],
        sha(&cli),
        "a migrated pristine bundled file must stay pristine"
    );

    // The API lists them, built-ins are protected, saves use the standard format.
    let listed = h.api.get("/api/skills").await;
    let by_name = |name: &str| {
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .cloned()
    };
    for skill in BUNDLED_SKILLS {
        assert_eq!(
            by_name(skill).map(|s| s["isBuiltIn"].clone()),
            Some(json!(true)),
            "{skill}"
        );
    }
    for (name, id) in [
        ("video", "video"),
        ("video-editing", "video"),
        ("space-authoring", "space"),
    ] {
        assert_eq!(by_name(name).expect("plugin skill")["pluginId"], id);
    }
    let release = by_name("release-notes").expect("migrated skill listed");
    assert_eq!(release["tools"], json!(["read", "grep"]));
    assert_eq!(release["isBuiltIn"], false);
    assert!(by_name("not-broken").is_none() && by_name("broken").is_none());
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            "/api/skills",
            Some(json!({"name": "manage-bots", "description": "mine", "instructions": "x"})),
        )
        .await;
    evidence.record("upsert.built_in", refused.clone());
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, saved) = h
        .api
        .call(
            Method::POST,
            "/api/skills",
            Some(json!({"name": "standup", "description": "Summarise yesterday: done, next, blocked.",
                        "instructions": "# Standup", "tools": ["history"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let written = std::fs::read_to_string(skills_dir.join("standup/SKILL.md")).unwrap();
    evidence.record("upsert.standup", json!(written));
    let standup = skill_format::parse_installed("standup", &written).unwrap();
    assert_eq!(
        standup.frontmatter.allowed_tools.as_deref(),
        Some("history")
    );

    // A skill lists the teammates that have it.
    let (status, teammate) = h
        .api
        .call(
            Method::POST,
            "/api/bots",
            Some(json!({"name": "note taker", "description": "Takes notes",
                        "systemPrompt": "You take notes.", "skills": "standup, manage-bots"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{teammate}");
    let listed = h.api.get("/api/skills").await;
    let skill = |name: &str| {
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .cloned()
            .unwrap()
    };
    // A bot created by name keeps that name as its display name.
    let taker_id = teammate["id"].as_str().unwrap();
    assert_eq!(
        uuid::Uuid::parse_str(taker_id).unwrap().get_version_num(),
        4
    );
    let taker = json!([{"id": taker_id, "name": "note taker"}]);
    assert_eq!(skill("standup")["usedBy"], taker);
    assert_eq!(skill("manage-bots")["usedBy"], taker);
    evidence.record(
        "skills.used_by",
        json!({"standup": skill("standup"), "manage-bots": skill("manage-bots")}),
    );

    let main = system_prompt(&h, rushdino_common::models::DESKTOP_CONVERSATION_ID).await;
    assert!(
        !main.contains("\n- manage-bots: "),
        "installed skills are discovered live rather than frozen into the prompt"
    );
    evidence.record("prompt.main", json!(main));

    // A restart keeps edits and restores deletions.
    let bundled = skills_dir.join("manage-bots/SKILL.md");
    let edited = std::fs::read_to_string(&bundled)
        .unwrap()
        .replace("# Manage bots", "# Manage bots (house rules)");
    std::fs::write(&bundled, &edited).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    assert_eq!(std::fs::read_to_string(&bundled).unwrap(), edited);
    std::fs::remove_file(&bundled).unwrap();
    let h = {
        drop(h);
        ToolHarness::start(home.path(), |_| {}).await
    };
    assert!(bundled.exists());
    let relisted = h.api.get("/api/skills").await;
    let names: BTreeSet<&str> = relisted["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    evidence.record("skills.restarted", json!(names));
    for skill in BUNDLED_SKILLS {
        assert!(names.contains(skill), "{skill} not listed after a restart");
    }

    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bundled_skills");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let manifest = json!({
        "test": "bundled_skills_install_and_survive_restarts",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "model": "recorded OpenAI-compatible stream (no live inference)",
        "runtimeHome": "disposable tempdir, removed after the test",
        "skills": BUNDLED_SKILLS,
        "events": evidence.0.len(),
    });
    let events: String = evidence.0.iter().map(|e| format!("{e}\n")).collect();
    let files = [
        (
            "manifest.json",
            serde_json::to_string_pretty(&manifest).unwrap() + "\n",
        ),
        ("events.jsonl", events),
        (
            "REPLAY.txt",
            "cargo test -p rushdino-server --test it bundled_skills:: -- --nocapture\n".to_owned(),
        ),
    ];
    let mut sums = String::new();
    for (name, content) in &files {
        std::fs::write(dir.join(name), content).expect("write evidence");
        sums.push_str(&format!("{}  {name}\n", sha(content)));
    }
    std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
}

#[tokio::test]
async fn video_skills_load_on_demand_and_main_and_a_peer_discover_the_same_actions() {
    use crate::support::server::wait_until;

    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let peer = h
        .api
        .post(
            "/api/bots",
            json!({
                "name":"editor","description":"Checks video edits","greet":false,"create":true,
                "systemPrompt":"Check the saved footage for the operator."
            }),
        )
        .await;
    let id = peer["id"].as_str().unwrap();
    for (query, name, evidence) in [
        ("screen recording motion", "video", "frame_times"),
        ("trim montage", "video-editing", "references/editing.md"),
        ("space-authoring", "space-authoring", "rush.call"),
    ] {
        let results = h
            .steps(
                "desktop",
                vec![
                    vec![("skills", json!({"action":"search","query":query,"limit":1}))],
                    vec![("skills", json!({"action":"load","name":name}))],
                ],
            )
            .await;
        let result = |index: usize| {
            serde_json::from_str::<Value>(results[index]["content"].as_str().unwrap()).unwrap()
        };
        assert_eq!(result(0)["skills"][0]["name"], name);
        assert!(result(1)["instructions"]
            .as_str()
            .unwrap()
            .contains(evidence));
    }
    let lookup = json!({"query":"video, space"});
    let main = h
        .tool_request("desktop", "tool_search", lookup.clone())
        .await
        .1;
    let again = h.tool_request("desktop", "tool_search", lookup).await.1;
    assert_eq!(turn_context(&main), turn_context(&again));
    assert_eq!(main["tools"], again["tools"]);

    *h.llm.tool_responder.lock().unwrap() = Some(std::sync::Arc::new(|request| {
        let last = request["messages"].as_array()?.last()?;
        (last["role"] == "user" && last["content"].as_str()?.contains("review-cut-"))
            .then(|| json!({"tool":"tool_search","args":{"query":"video, space"}}))
    }));
    let peer_turn = async |marker: &'static str| {
        let reply = h
            .api
            .post(
                &format!("/api/bots/{id}/messages"),
                json!({"message":marker}),
            )
            .await;
        assert_eq!(reply["agentId"], id);
        assert_eq!(reply["conversationId"], format!("desktop-peer:{id}"));
        wait_until("peer video discovery", || async {
            h.requests
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|r| {
                    r["messages"].as_array().is_some_and(|m| {
                        m.last().is_some_and(|last| last["role"] == "tool")
                            && m.iter()
                                .rev()
                                .find(|entry| entry["role"] == "user")
                                .is_some_and(|user| {
                                    user["content"].as_str().is_some_and(|c| c.contains(marker))
                                })
                    })
                })
                .cloned()
        })
        .await
    };
    let editor = peer_turn("review-cut-one").await;
    let next = peer_turn("review-cut-two").await;
    assert_eq!(turn_context(&editor), turn_context(&next));
    assert_eq!(editor["tools"], next["tools"]);
    let mut main_actions = None;
    for request in [&main, &editor] {
        let tools = request["tools"].as_array().unwrap();
        let definition = |name: &str| {
            let matches: Vec<_> = tools
                .iter()
                .filter(|t| t["function"]["name"] == name)
                .collect();
            assert_eq!(matches.len(), 1, "{name}");
            &matches[0]["function"]
        };
        let hint = definition("tool_search")["description"].as_str().unwrap();
        assert_eq!(
            hint.split_whitespace().filter(|s| *s == "video").count(),
            1,
            "{hint}"
        );
        let space = definition("space")["description"].as_str().unwrap();
        assert_eq!(space.matches("space-authoring").count(), 1, "{space}");
        assert!(
            !space.contains("rush.call"),
            "authoring guide leaked into menu"
        );
        let wait = definition("space")["parameters"]["properties"]["wait_ms"]["description"]
            .as_str()
            .unwrap();
        assert!(!wait.contains("MP4"), "{wait}");
        let fields = &definition("space")["parameters"]["properties"];
        assert!(fields.get("page").is_none() && fields.get("cells").is_none());
        assert!(!fields["kind"].to_string().contains("slides"));
        let actions = definition("video")["parameters"]["properties"]["action"]["oneOf"]
            .as_array()
            .unwrap();
        if let Some(expected) = main_actions {
            assert_eq!(actions, expected, "peer and Main video actions differ");
        } else {
            main_actions = Some(actions);
        }
        assert_eq!(
            actions
                .iter()
                .filter(|action| action["description"]
                    .as_str()
                    .is_some_and(|text| text.contains("before the first MP4 render")))
                .count(),
            1
        );
        for name in [
            "look",
            "transcribe",
            "extract_audio",
            "retouch",
            "cut",
            "verify",
            "listen_audio",
            "transcribe_words",
            "inspect_audio",
            "review_joins",
        ] {
            assert_eq!(
                actions.iter().filter(|a| a["const"] == name).count(),
                1,
                "{name}"
            );
        }
        assert!(!turn_context(request).contains("frame_times"));
    }
    h.stop().await;
}
