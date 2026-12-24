//! A chat where bots split the work themselves, over the signed API and a scripted model:
//! the quick read picks who speaks, each takes a part, a dependent part starts by itself and
//! the lead posts one summary.
use std::sync::{atomic::Ordering, Arc};

use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    dreaming::{noul, DreamEnv},
    signed::Signed,
    text_of,
    tool_llm::{Llm, ToolHarness},
};

async fn bot(api: &Signed, name: &str, role: &str) -> String {
    let result = api
        .post(
            "/api/agents",
            json!({
                "name": name, "description": role, "systemPrompt": format!("You are {name}."),
                "inboxEnabled": true, "greet": false, "create": true
            }),
        )
        .await;
    result["id"].as_str().expect("bot id").to_owned()
}

/// What a request asks of a bot in a group: its slug and the prompt of this turn.
fn turn(request: &Value) -> Option<(String, String)> {
    let messages = request["messages"].as_array()?;
    let prompt = text_of(messages.iter().rfind(|message| {
        message["role"] == "user" && text_of(message).contains("in the group chat")
    })?);
    let slug = prompt
        .split_once("You are @")?
        .1
        .split_once(' ')?
        .0
        .to_owned();
    Some((slug, prompt))
}

/// Whether the model has not answered this turn yet.
fn first_step(request: &Value) -> bool {
    request["messages"].as_array().is_some_and(|messages| {
        messages
            .iter()
            .rposition(|message| message["role"] == "user")
            .is_some_and(|user| {
                messages[user..]
                    .iter()
                    .all(|message| message["role"] != "assistant")
            })
    })
}

fn quick_read(request: &Value) -> bool {
    request["messages"][0]
        .to_string()
        .contains("who in a group chat acts on its newest message")
}

/// Formatting and a file link, which a group's messages keep.
const SUMMARY: &str = "The song has **words** and drums: [song](rushdino://space/a1/Rain.song).";

/// Two bots: `lyrics` first, then `drums`, whose part waits for the words.
fn script(llm: &Llm) {
    *llm.responder.lock().unwrap() = Some(Arc::new(|request| {
        if quick_read(request) {
            return Some(r#"{"members":["lyrics","drums"]}"#.to_owned());
        }
        let (slug, prompt) = turn(request)?;
        Some(if prompt.contains("it is your turn to speak") {
            format!("{slug} takes a part.")
        } else if prompt.contains("Do your part now") {
            format!("{slug} is finished.")
        } else if prompt.contains("Every part is done") {
            SUMMARY.to_owned()
        } else {
            "[NO_REPLY]".to_owned()
        })
    }));
    *llm.tool_responder.lock().unwrap() = Some(Arc::new(|request| {
        let (slug, prompt) = turn(request)?;
        if !first_step(request) || slug == "main" {
            return None;
        }
        if prompt.contains("Do your part now") {
            return Some(json!({"tool":"group_chat","args":{
                "action":"complete_task","status":"completed","body":format!("{slug} result")}}));
        }
        if !prompt.contains("it is your turn to speak") {
            return None;
        }
        // The part another bot already took: `- "Words" (<id>): @lyrics, under way`.
        let after: Vec<&str> = prompt
            .split_once("- \"Words\" (")
            .and_then(|(_, rest)| rest.split_once(')'))
            .map(|(id, _)| id)
            .into_iter()
            .collect();
        let title = if slug == "lyrics" { "Words" } else { "Drums" };
        Some(json!({"tool":"group_chat","args":{
            "action":"create_task","title":title,"description":"for the song","after":after}}))
    }));
}

/// Fails every model call `lyrics` makes for its part while `when` holds for the prompt. The
/// turn in which it took the part goes through.
fn fail_lyrics(llm: &Llm, when: impl Fn(&str) -> bool + Send + Sync + 'static) {
    let fail = llm.fail_next_reply.clone();
    let scripted = llm.tool_responder.lock().unwrap().clone().unwrap();
    *llm.tool_responder.lock().unwrap() = Some(Arc::new(move |request| {
        if turn(request).is_some_and(|(slug, prompt)| {
            slug == "lyrics" && prompt.contains("Do your part now") && when(&prompt)
        }) {
            fail.store(true, Ordering::SeqCst);
        }
        scripted(request)
    }));
}

async fn song(api: &Signed, message: &str) -> (String, Value) {
    let space = crate::personal_space::local_space(api, &[("Rain.song", "song")]).await;
    let route = format!("/api/spaces/{space}/files/messages");
    let sent = api
        .post(&route, json!({"path":"Rain.song","message":message}))
        .await;
    (route, sent)
}

fn bodies(chat: &Value) -> Vec<(&str, &str)> {
    let main = chat["group"]["lead"].as_str().unwrap();
    chat["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            let author = message["author"].as_str().unwrap();
            let author = if author == main { "lead" } else { author };
            (author, message["body"].as_str().unwrap())
        })
        .collect()
}

#[tokio::test]
async fn bots_in_a_files_chat_split_the_message_and_the_lead_sums_it_up() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let lyrics = bot(&h.api, "lyrics", "Writes words for songs").await;
    let drums = bot(&h.api, "drums", "Programs drums").await;
    script(&h.llm);
    let (_, sent) = song(&h.api, "Write a rainy song with words and drums").await;
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    assert_eq!(chat["round"]["state"], "done", "{chat}");
    let said = bodies(&chat);
    assert_eq!(
        said.first().unwrap(),
        &("operator", "Write a rainy song with words and drums"),
        "{chat}"
    );
    let at = |author: &str, body: &str| {
        said.iter()
            .position(|line| *line == (author, body))
            .unwrap_or_else(|| panic!("{author} never said {body:?}: {said:?}"))
    };
    let took_words = at(&lyrics, "lyrics takes a part.");
    let took_drums = at(&drums, "drums takes a part.");
    let words = at(&lyrics, "lyrics is finished.");
    let drums_done = at(&drums, "drums is finished.");
    let summary = at("lead", SUMMARY);
    assert!(took_words < took_drums, "one at a time: {said:?}");
    assert!(words < drums_done, "the drums wait for the words: {said:?}");
    assert_eq!(summary, said.len() - 1, "one summary, last: {said:?}");
    assert_eq!(said.len(), 6, "{said:?}");
    let parts = chat["round"]["parts"].as_array().unwrap();
    let held: Vec<_> = parts
        .iter()
        .map(|part| {
            (
                part["title"].as_str().unwrap(),
                part["owner"].as_str().unwrap(),
                part["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        held,
        [
            ("Words", lyrics.as_str(), "completed"),
            ("Drums", drums.as_str(), "completed")
        ]
    );
    assert_eq!(chat["round"]["working"], json!([]));
    // A file's chat stays with its file.
    assert_eq!(h.api.get("/api/groups").await["items"], json!([]));
    // Every bot could reach the file and the group from its first step.
    for request in h.requests.lock().unwrap().iter() {
        if turn(request).is_some() && !quick_read(request) {
            let tools: Vec<_> = request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|tool| tool["function"]["name"].as_str())
                .collect();
            assert!(tools.contains(&"group_chat"), "{tools:?}");
            assert!(tools.contains(&"space"), "{tools:?}");
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn jev_picks_who_speaks_and_who_takes_over_a_failed_part() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let api = env.api();
    let lyrics = bot(api, "lyrics", "Writes words for songs").await;
    let drums = bot(api, "drums", "Programs drums").await;
    bot(api, "art", "Draws covers").await;
    script(&env.llm);
    env.jev.answer_with(|name, _, state| {
        let message = state["message"].as_str()?;
        Some(noul(if name == "several" {
            f64::from(u8::from(message.contains(" and ")))
        } else {
            let index: usize = name.strip_prefix("member_")?.parse().ok()?;
            match state["members"][index]["slug"].as_str()? {
                "lyrics" if message.contains("words") => 0.9,
                "drums" if message.contains("drums") => 0.8,
                // Related to any song, and still not its job when another fits better.
                "drums" => 0.6,
                _ => 0.1,
            }
        }))
    });
    let (route, sent) = song(api, "Write a rainy song with words and drums").await;
    let group = sent["file"]["groupId"].as_str().unwrap();
    let chat = api.wait_group(group).await;
    let speakers = |chat: &Value, said: &str| -> Vec<String> {
        bodies(chat)
            .iter()
            .filter(|(_, body)| body.contains(said))
            .map(|(author, _)| (*author).to_owned())
            .collect()
    };
    assert_eq!(speakers(&chat, "takes a part"), [lyrics.as_str(), &drums]);

    let old = chat["round"]["id"].clone();
    api.post(
        &route,
        json!({"path":"Rain.song","message":"Shorter words"}),
    )
    .await;
    let chat = crate::support::server::wait_until("the second round", || async {
        let chat = api.wait_group(group).await;
        (chat["round"]["id"] != old).then_some(chat)
    })
    .await;
    assert_eq!(
        speakers(&chat, "takes a part"),
        [lyrics.as_str(), &drums, &lyrics],
        "one role covers it: {chat}"
    );

    let old = chat["round"]["id"].clone();
    fail_lyrics(&env.llm, |_| true);
    api.post(&route, json!({"path":"Rain.song","message":"Other words"}))
        .await;
    let chat = crate::support::server::wait_until("the third round", || async {
        let chat = api.wait_group(group).await;
        (chat["round"]["id"] != old).then_some(chat)
    })
    .await;
    let part = &chat["round"]["parts"][0];
    assert_eq!(
        (&part["owner"], &part["status"]),
        (&json!(drums), &json!("completed")),
        "the next best fit took it over: {chat}"
    );
    assert!(
        !env.llm.requests.lock().unwrap().iter().any(quick_read),
        "no model call where Jev answers"
    );
}

/// A chat whose lead works through the Codex CLI, with a message that shares no word with any
/// bot's profile, so only a model can tell who it is for.
#[cfg(unix)]
#[tokio::test]
async fn the_quick_read_runs_on_a_lead_that_works_through_codex() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let codex = home.path().join("codex");
    std::fs::write(
        &codex,
        r#"#!/bin/sh
case "$1" in
  --version) echo "codex-test";;
  login) echo "Logged in using ChatGPT";;
  app-server)
    while IFS= read -r line; do
      case "$line" in
        *'"initialize"'*) echo '{"id":1,"result":{}}';;
        *'"model/list"'*) echo '{"id":2,"result":{"data":[{"id":"gpt-6.2-astra","isDefault":true}]}}'; exit 0;;
      esac
    done;;
  exec)
    case "$(cat)" in
      *"who in a group chat acts on its newest message"*) said='{\"members\":[\"drums\"]}';;
      *) said='[NO_REPLY]';;
    esac
    printf '%s\n' "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"$said\"}}"
    echo '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}';;
  *) exit 1;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let h = ToolHarness::start(home.path(), |config| {
        config.dreaming.scheduled = false;
        config.local_clis.home = Some(home.path().to_owned());
        config.local_clis.bin_dirs = vec![home.path().to_owned()];
        config.local_clis.discover_system_paths = false;
    })
    .await;
    let lead = bot(&h.api, "conductor", "Leads the band").await;
    let lyrics = bot(&h.api, "lyrics", "Writes words for songs").await;
    let drums = bot(&h.api, "drums", "Programs drums").await;
    h.api
        .send(
            Method::PATCH,
            "/api/agents/conductor",
            json!({"profileId":"cli:codex","model":"gpt-6.2-astra"}),
        )
        .await;
    script(&h.llm);
    let group = h
        .api
        .post(
            "/api/groups",
            json!({"title":"Band","lead":lead,"members":[lead, lyrics, drums]}),
        )
        .await;
    let group = group["id"].as_str().unwrap();
    h.api
        .post(
            &format!("/api/groups/{group}/messages"),
            json!({"body":"Thêm nhịp trống cho bài mưa"}),
        )
        .await;
    let chat = h.api.wait_group(group).await;
    let took: Vec<_> = bodies(&chat)
        .into_iter()
        .filter(|(_, body)| body.contains("takes a part"))
        .collect();
    assert_eq!(took, [(drums.as_str(), "drums takes a part.")], "{chat}");
    // What the read cost is in the usage figures.
    let usage = h
        .api
        .get("/api/metrics/compare?purpose=group_hearing&groupBy=provider")
        .await;
    let groups = usage["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{usage}");
    assert_eq!(groups[0]["figures"]["calls"], 1, "{usage}");
    assert!(
        groups[0]["figures"]["tokensPerTurn"]["prompt"].as_f64() > Some(0.0),
        "{usage}"
    );
    h.stop().await;
}

#[tokio::test]
async fn a_bot_cut_off_in_its_part_finishes_it_on_its_second_try() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let lyrics = bot(&h.api, "lyrics", "Writes words for songs").await;
    bot(&h.api, "drums", "Programs drums").await;
    script(&h.llm);
    // The second try reads that the first one was cut off.
    fail_lyrics(&h.llm, |prompt| {
        !prompt.contains("@lyrics was cut off and tries again")
    });
    let (_, sent) = song(&h.api, "Write a rainy song with words and drums").await;
    let group = sent["file"]["groupId"].as_str().unwrap();
    let path = format!("/api/groups/{group}");
    let waiting = crate::support::server::wait_until("the second try", || async {
        let chat = h.api.get(&path).await;
        let turns = chat["round"]["working"].as_array().unwrap().clone();
        turns.into_iter().find(|turn| turn["state"] == "retrying")
    })
    .await;
    assert_eq!(waiting["botId"], json!(lyrics));
    let chat = h.api.wait_group(group).await;
    assert_eq!(chat["round"]["state"], "done", "{chat}");
    let words = &chat["round"]["parts"][0];
    assert_eq!(
        (&words["owner"], &words["status"]),
        (&json!(lyrics), &json!("completed")),
        "{chat}"
    );
    assert!(
        chat["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|post| post["deliveries"].as_array().unwrap())
            .all(|sent| sent["error"].is_null()),
        "nothing says it failed: {chat}"
    );
    h.stop().await;
}

#[tokio::test]
async fn stop_ends_every_bot_and_a_new_message_starts_over() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    bot(&h.api, "lyrics", "Writes words for songs").await;
    bot(&h.api, "drums", "Programs drums").await;
    script(&h.llm);
    let held = h.llm.pause_request_containing("Do your part now");
    let (route, sent) = song(&h.api, "Write a rainy song with words and drums").await;
    held.wait_for_request().await;
    let group = sent["file"]["groupId"].as_str().unwrap();
    let path = format!("/api/groups/{group}");
    let stopped = h.api.post(&format!("{path}/stop"), json!({})).await;
    // The next bot may be speaking while this one works.
    assert_ne!(stopped["stopped"], 0, "{stopped}");
    held.release();
    let chat = h.api.wait_group(group).await;
    assert_eq!(chat["round"]["state"], "stopped", "{chat}");
    assert_eq!(chat["round"]["working"], json!([]), "{chat}");
    assert!(
        !bodies(&chat)
            .iter()
            .any(|(_, body)| body.contains("finished")),
        "{chat}"
    );
    // Nothing is left to stop.
    let again = h.api.post(&format!("{path}/stop"), json!({})).await;
    assert_eq!(again["stopped"], 0, "{again}");
    let old = chat["round"]["id"].clone();
    h.api
        .post(&route, json!({"path":"Rain.song","message":"Try again"}))
        .await;
    let chat = crate::support::server::wait_until("the new round", || async {
        let chat = h.api.wait_group(group).await;
        (chat["round"]["id"] != old).then_some(chat)
    })
    .await;
    assert_eq!(chat["round"]["state"], "done", "{chat}");
    h.stop().await;
}

#[tokio::test]
async fn a_message_reaches_the_bot_at_work_without_starting_it_over() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let lyrics = bot(&h.api, "lyrics", "Writes words for songs").await;
    script(&h.llm);
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|request| {
        if quick_read(request) {
            return Some(r#"{"members":["lyrics"]}"#.to_owned());
        }
        let (_, prompt) = turn(request)?;
        Some(if request["messages"].to_string().contains("Make it sad") {
            "Now it is sad.".to_owned()
        } else if prompt.contains("it is your turn to speak") {
            "On it.".to_owned()
        } else {
            "Finished.".to_owned()
        })
    }));
    let held = h.llm.pause_request_containing("Do your part now");
    let (route, sent) = song(&h.api, "Write the words").await;
    held.wait_for_request().await;
    // Its next model call reads this.
    h.api
        .post(&route, json!({"path":"Rain.song","message":"Make it sad"}))
        .await;
    held.release();
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    assert!(
        bodies(&chat).contains(&(lyrics.as_str(), "Now it is sad.")),
        "{chat}"
    );
    let work_turns: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM group_wakes WHERE bot_id=? AND phase='work'")
            .bind(&lyrics)
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(work_turns, 1, "the work went on: {chat}");
    h.stop().await;
}

#[tokio::test]
async fn a_card_the_operator_gives_a_member_starts_at_once() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let writer = bot(&h.api, "writer", "Writes").await;
    let group = h
        .api
        .post(
            "/api/groups",
            json!({"title":"Launch","lead":writer,"members":[writer]}),
        )
        .await;
    let path = format!("/api/groups/{}", group["id"].as_str().unwrap());
    let card = h
        .api
        .post(
            &format!("{path}/tasks"),
            json!({"title":"Announcement","assignee":writer}),
        )
        .await;
    let sent: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_messages WHERE to_agent=? AND content LIKE '%Announcement%'",
    )
    .bind(&writer)
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(sent, 1, "{card}");
    // One nobody holds waits on the list.
    let (status, open) = h
        .api
        .call(
            Method::POST,
            &format!("{path}/tasks"),
            Some(json!({"title":"Someday"})),
        )
        .await;
    assert!(status.is_success(), "{open}");
    assert_eq!(open["status"], "todo", "{open}");
    h.stop().await;
}
