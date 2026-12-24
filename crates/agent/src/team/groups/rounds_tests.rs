use std::{collections::HashMap, sync::Arc};

use sqlx::SqlitePool;

use super::*;
use crate::{
    bot_tasks::{BotTaskStore, CreateBotTaskInput, Report},
    groups::{CreateGroup, GroupMessage, Groups, PostMessage},
};

/// A group of Main (the lead) and three bots, driven one turn at a time without a model.
struct Team {
    pool: Arc<SqlitePool>,
    store: Arc<AgentMessageStore>,
    groups: Groups,
    group: String,
    bots: HashMap<String, String>,
}

impl Team {
    async fn new() -> Self {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        for (slug, role) in [
            ("lyrics", "Writes lyrics"),
            ("drums", "Drum patterns and rhythm"),
            ("mixer", "Mixing and mastering"),
        ] {
            sqlx::query("INSERT INTO bots(id,slug,display_name,description,inbox_enabled) VALUES(?,?,?,?,1)")
                .bind(Uuid::new_v4().to_string())
                .bind(slug)
                .bind(slug)
                .bind(role)
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
        let bots: HashMap<String, String> = sqlx::query_as("SELECT slug,id FROM bots")
            .fetch_all(pool.as_ref())
            .await
            .unwrap()
            .into_iter()
            .collect();
        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let groups = Groups::new(store.clone());
        let group = groups
            .create(
                "operator",
                CreateGroup {
                    title: "Song".into(),
                    members: vec!["lyrics".into(), "drums".into(), "mixer".into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .id;
        Self {
            pool,
            store,
            groups,
            group,
            bots,
        }
    }

    async fn post(&self, body: &str) -> GroupMessage {
        self.groups
            .post(
                "operator",
                &self.group,
                PostMessage {
                    body: body.into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
    }

    /// The quick read picks these bots for the newest message.
    async fn hear(&self, picked: &[&str]) {
        let (round, post) = super::super::hearing::waiting(&self.pool)
            .await
            .unwrap()
            .remove(0);
        let picked: Vec<String> = picked.iter().map(|slug| self.bots[*slug].clone()).collect();
        heard(&self.store, &round, &post, &picked).await.unwrap();
    }

    /// The quick read picks this bot for the part that lost its owner.
    async fn hand_over(&self, to: &str) {
        let part = parts::ownerless(&self.pool).await.unwrap().remove(0);
        let mut conn = self.pool.acquire().await.unwrap();
        let free = parts::untried(&mut conn, &self.group, &part).await.unwrap();
        drop(conn);
        assert!(free.iter().any(|member| member.slug == to), "{free:?}");
        parts::give(&self.store, &part, Some(&self.bots[to]))
            .await
            .unwrap();
    }

    /// Queued turns as "bot phase", oldest first.
    async fn queue(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT b.slug||' '||w.phase FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
             JOIN bots b ON b.id=w.bot_id WHERE a.state='pending' AND w.cancelled=0 ORDER BY w.rowid",
        )
        .fetch_all(self.pool.as_ref())
        .await
        .unwrap()
    }

    async fn begin(&self, slug: &str) -> String {
        let id: String = sqlx::query_scalar(
            "SELECT w.message_id FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
             WHERE w.bot_id=? AND a.state='pending' AND w.cancelled=0 ORDER BY w.rowid LIMIT 1",
        )
        .bind(&self.bots[slug])
        .fetch_one(self.pool.as_ref())
        .await
        .unwrap_or_else(|_| panic!("{slug} has no turn queued"));
        sqlx::query("UPDATE agent_messages SET state='processing' WHERE id=?")
            .bind(&id)
            .execute(self.pool.as_ref())
            .await
            .unwrap();
        id
    }

    async fn end(&self, turn: &str, answer: &str) {
        wakes::after_turn(&self.store, turn, answer).await.unwrap();
    }

    async fn turn(&self, slug: &str, answer: &str) {
        let turn = self.begin(slug).await;
        self.end(&turn, answer).await;
    }

    async fn fail(&self, slug: &str, reason: &str) {
        self.fail_turn(slug, reason, true).await;
    }

    /// `again` is whether another try could help.
    async fn fail_turn(&self, slug: &str, reason: &str, again: bool) {
        let turn = self.begin(slug).await;
        self.store.mark_failed(&turn, reason).await.unwrap();
        after_failure(&self.store, &turn, again).await.unwrap();
    }

    /// What the chat shows of the bots at work, as "bot state".
    async fn at_work(&self) -> Vec<String> {
        let view = self.groups.get("operator", &self.group, None, 50).await;
        let turns = view.unwrap().round.unwrap().working;
        turns
            .iter()
            .map(|turn| {
                let (slug, _) = self
                    .bots
                    .iter()
                    .find(|(_, id)| **id == turn.bot_id)
                    .unwrap();
                format!("{slug} {}", turn.state)
            })
            .collect()
    }

    async fn notes(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT body FROM bot_task_notes ORDER BY rowid")
            .fetch_all(self.pool.as_ref())
            .await
            .unwrap()
    }

    /// What `group_chat create_task` does in a turn of `slug`.
    async fn take(&self, slug: &str, title: &str, after: &[&str]) -> Result<String> {
        let after: Vec<String> = after.iter().map(|id| (*id).to_owned()).collect();
        let round = parts::check_new(&self.pool, &self.group, None, title, &after).await?;
        let task = self.card(slug, title).await?;
        parts::add(&self.pool, &round, &task, &after).await?;
        Ok(task)
    }

    async fn card(&self, slug: &str, title: &str) -> Result<String> {
        let task = BotTaskStore::new(self.pool.clone())
            .create_in_group(
                CreateBotTaskInput {
                    title: title.into(),
                    assigned_agent: Some(self.bots[slug].clone()),
                    created_by: Some(self.bots[slug].clone()),
                    ..Default::default()
                },
                Some(&self.group),
            )
            .await?;
        Ok(task.id)
    }

    /// The parts as "title: owner status".
    async fn parts(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT t.title||': '||b.slug||' '||t.status FROM group_parts p JOIN bot_tasks t ON t.id=p.task_id \
             JOIN bots b ON b.id=t.assigned_agent ORDER BY p.position",
        )
        .fetch_all(self.pool.as_ref())
        .await
        .unwrap()
    }

    async fn turns(&self) -> i64 {
        sqlx::query_scalar("SELECT turns FROM group_rounds")
            .fetch_one(self.pool.as_ref())
            .await
            .unwrap()
    }

    async fn state(&self) -> String {
        sqlx::query_scalar("SELECT state FROM group_rounds ORDER BY created_at DESC LIMIT 1")
            .fetch_one(self.pool.as_ref())
            .await
            .unwrap()
    }

    async fn last_post(&self) -> String {
        sqlx::query_scalar("SELECT body FROM group_messages ORDER BY seq DESC LIMIT 1")
            .fetch_one(self.pool.as_ref())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn picked_bots_speak_in_turn_take_parts_and_the_lead_closes() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    assert!(
        team.queue().await.is_empty(),
        "nobody runs before the quick read"
    );
    team.hear(&["drums", "lyrics", "mixer"]).await;
    assert_eq!(team.queue().await, ["drums take"]);

    let turn = team.begin("drums").await;
    let (_, input) = wakes::turn_input(&team.pool, &turn).await.unwrap().unwrap();
    assert!(input.contains("After you: @lyrics, @mixer."), "{input}");
    let drums = team.take("drums", "Chorus drums", &[]).await.unwrap();
    team.end(&turn, "I take the drums.").await;
    // Its part starts while the next bot speaks.
    assert_eq!(team.queue().await, ["drums work", "lyrics take"]);

    let turn = team.begin("lyrics").await;
    let (_, input) = wakes::turn_input(&team.pool, &turn).await.unwrap().unwrap();
    assert!(input.contains("\"Chorus drums\""), "{input}");
    assert!(input.contains("@drums, under way"), "{input}");
    // One owner per part.
    assert!(team.take("lyrics", "chorus drums ", &[]).await.is_err());
    team.end(&turn, "[NO_REPLY]").await;

    let turn = team.begin("mixer").await;
    team.take("mixer", "Mix", &[&drums]).await.unwrap();
    team.end(&turn, "I mix once the drums are in.").await;
    assert_eq!(team.queue().await, ["drums work"], "the mix waits");
    assert_eq!(
        team.parts().await,
        ["Chorus drums: drums in_progress", "Mix: mixer todo"]
    );

    team.turn("drums", "Kick doubled in the chorus.").await;
    assert_eq!(
        team.queue().await,
        ["mixer work"],
        "the mix starts by itself"
    );
    team.turn("mixer", "Mixed.").await;
    assert_eq!(team.queue().await, ["main close"]);
    team.turn("main", "The chorus is bigger: double kick, new mix.")
        .await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");
    assert_eq!(
        team.parts().await,
        ["Chorus drums: drums completed", "Mix: mixer completed"]
    );
}

impl Team {
    /// What `group_chat complete_task` does in a turn of `slug`.
    async fn complete(&self, slug: &str, task: &str) {
        let mut conn = self.pool.acquire().await.unwrap();
        let report = Report {
            summary: Some("done"),
            checked: Some("played it twice"),
            ..Default::default()
        };
        BotTaskStore::complete_in(&mut conn, task, &self.bots[slug], report)
            .await
            .unwrap();
    }

    async fn say(&self, slug: &str, body: &str) -> Result<GroupMessage> {
        let message = PostMessage {
            body: body.into(),
            ..Default::default()
        };
        self.groups
            .say(&self.bots[slug], &self.group, message)
            .await
    }

    async fn prompt(&self, turn: &str) -> String {
        wakes::turn_input(&self.pool, turn)
            .await
            .unwrap()
            .unwrap()
            .1
    }
}

#[tokio::test]
async fn a_part_starts_with_the_last_words_of_the_one_it_waited_for() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    team.hear(&["drums", "mixer"]).await;
    let turn = team.begin("drums").await;
    let drums = team.take("drums", "Chorus drums", &[]).await.unwrap();
    team.end(&turn, "I take the drums.").await;
    let turn = team.begin("mixer").await;
    team.take("mixer", "Mix", &[&drums]).await.unwrap();
    team.end(&turn, "I mix after that.").await;

    let turn = team.begin("drums").await;
    team.complete("drums", &drums).await;
    tick(&team.store).await.unwrap();
    assert!(
        team.queue().await.is_empty(),
        "the drummer is still writing what the mix has to know"
    );
    team.end(&turn, "@mixer the kick is doubled, keep it dry.")
        .await;
    assert_eq!(team.queue().await, ["mixer work"], "one turn, not two");
    let turn = team.begin("mixer").await;
    let input = team.prompt(&turn).await;
    assert!(input.contains("keep it dry"), "{input}");
}

#[tokio::test]
async fn the_leads_own_last_part_is_the_summary() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    team.hear(&["drums", "main"]).await;
    let turn = team.begin("drums").await;
    let drums = team.take("drums", "Chorus drums", &[]).await.unwrap();
    team.end(&turn, "I take the drums.").await;
    let turn = team.begin("main").await;
    team.take("main", "Listen to it all", &[&drums])
        .await
        .unwrap();
    team.end(&turn, "I check it at the end.").await;

    let turn = team.begin("drums").await;
    let input = team.prompt(&turn).await;
    assert!(!input.contains("You are the lead"), "{input}");
    team.end(&turn, "Kick doubled.").await;
    let turn = team.begin("main").await;
    let input = team.prompt(&turn).await;
    assert!(input.contains("summary of the whole message"), "{input}");
    team.end(&turn, "The chorus is bigger: drums doubled the kick.")
        .await;
    assert!(team.queue().await.is_empty(), "said once");
    assert_eq!(team.state().await, "done");
}

#[tokio::test]
async fn the_lead_looks_again_at_what_it_sent_back() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    team.hear(&["drums", "lyrics"]).await;
    for (slug, part) in [("drums", "Chorus drums"), ("lyrics", "Chorus words")] {
        let turn = team.begin(slug).await;
        team.take(slug, part, &[]).await.unwrap();
        team.end(&turn, &format!("I take {part}.")).await;
        team.turn(slug, &format!("{part} are in.")).await;
    }
    assert_eq!(team.queue().await, ["main close"]);
    team.turn("main", "@drums the kick clips in bar 3.").await;
    assert_eq!(team.queue().await, ["drums reply"]);
    team.turn("drums", "Fixed, it peaks at -1 dB.").await;
    assert_eq!(team.queue().await, ["main close"]);
    team.turn("main", "The chorus is bigger.").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");
}

#[tokio::test]
async fn the_lead_concludes_once_its_teammates_are_done_talking() {
    let team = Team::new().await;
    team.post("Verse or chorus first?").await;
    team.hear(&["drums", "lyrics", "main"]).await;
    let mut parts = Vec::new();
    for (slug, part) in [("drums", "Rhythm view"), ("lyrics", "Words view")] {
        let turn = team.begin(slug).await;
        parts.push(team.take(slug, part, &[]).await.unwrap());
        team.end(&turn, &format!("I take the {part}.")).await;
    }
    let turn = team.begin("main").await;
    team.take("main", "Decide", &[&parts[0], &parts[1]])
        .await
        .unwrap();
    team.end(&turn, "I decide from both.").await;

    team.turn("drums", "Chorus first.").await;
    let turn = team.begin("lyrics").await;
    team.complete("lyrics", &parts[1]).await;
    team.end(
        &turn,
        "@drums verse first, the words build up. @main see that.",
    )
    .await;
    assert_eq!(
        team.queue().await,
        ["drums reply"],
        "the lead reads it when it decides, after the answer"
    );
    team.turn("drums", "Fair, verse first.").await;
    assert_eq!(team.queue().await, ["main work"]);
    let turn = team.begin("main").await;
    let input = team.prompt(&turn).await;
    assert!(input.contains("Fair, verse first."), "{input}");
    assert!(input.contains("@lyrics, done: done"), "{input}");
}

#[tokio::test]
async fn talk_leaves_the_last_turns_to_the_parts() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    team.hear(&["drums", "mixer"]).await;
    let turn = team.begin("drums").await;
    let drums = team.take("drums", "Chorus drums", &[]).await.unwrap();
    team.end(&turn, "I take the drums.").await;
    let turn = team.begin("mixer").await;
    team.take("mixer", "Mix", &[&drums]).await.unwrap();
    team.end(&turn, "I mix after that.").await;
    sqlx::query("UPDATE group_rounds SET turns=?")
        .bind(MAX_TURNS - 1)
        .execute(team.pool.as_ref())
        .await
        .unwrap();

    let turn = team.begin("drums").await;
    team.say("drums", "@lyrics how many bars?").await.unwrap();
    assert!(team.queue().await.is_empty(), "the mix needs the last turn");
    assert_eq!(team.state().await, "open");
    team.end(&turn, "Kick doubled.").await;
    assert_eq!(team.queue().await, ["mixer work"]);
}

#[tokio::test]
async fn a_bot_can_speak_while_it_works() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    team.hear(&["drums", "lyrics"]).await;
    let turn = team.begin("drums").await;
    team.take("drums", "Chorus drums", &[]).await.unwrap();
    team.end(&turn, "I take the drums.").await;
    let work = team.begin("drums").await;
    team.turn("lyrics", "[NO_REPLY]").await;

    team.say("drums", "The chorus is at 92 BPM.").await.unwrap();
    assert!(team.queue().await.is_empty(), "nobody was named");
    let said = team.say("drums", "@lyrics eight bars, not four.").await;
    assert_eq!(said.unwrap().deliveries.len(), 1);
    assert_eq!(team.queue().await, ["lyrics reply"]);
    team.say("drums", "@lyrics and the last one is empty.")
        .await
        .unwrap();
    assert_eq!(team.queue().await, ["lyrics reply"], "it reads both");
    assert_eq!(team.parts().await, ["Chorus drums: drums in_progress"]);
    team.turn("lyrics", "[NO_REPLY]").await;
    team.end(&work, "Kick doubled.").await;
    assert_eq!(team.state().await, "done");

    // A bot whose work the operator stopped starts nothing new.
    assert!(team.say("drums", "@lyrics one more thing").await.is_err());
}

impl Team {
    /// Gives a turn that has begun a run, as the model working on it has.
    async fn runs(&self, slug: &str, turn: &str) {
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES('run','assistant','running','s',NULL,'t','i','p','m','now','now')")
            .execute(self.pool.as_ref()).await.unwrap();
        sqlx::query("INSERT INTO peer_inbox_runs(message_id,run_id) VALUES(?,'run')")
            .bind(turn)
            .execute(self.pool.as_ref())
            .await
            .unwrap();
        let conversation = wakes::conversation_id(&self.group, &self.bots[slug]);
        crate::conversation::ConversationManager::new(self.pool.clone())
            .create_agent_conversation_with_id(&conversation, "Group turn")
            .await
            .unwrap();
    }

    /// What the run has taken in after another look at the chat.
    async fn hears(&self, slug: &str, ending: bool) -> Vec<String> {
        let conversation = wakes::conversation_id(&self.group, &self.bots[slug]);
        wakes::absorb(&self.pool, &conversation, "run", ending)
            .await
            .unwrap();
        sqlx::query_scalar(
            "SELECT m.content FROM run_steering s JOIN messages m ON m.id=s.message_id ORDER BY s.sequence",
        )
        .fetch_all(self.pool.as_ref())
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn a_bot_at_work_hears_what_its_teammates_say_to_it() {
    let team = Team::new().await;
    team.post("Make the chorus bigger").await;
    team.hear(&["drums", "mixer"]).await;
    for (slug, part) in [("drums", "Chorus drums"), ("mixer", "Mix")] {
        let turn = team.begin(slug).await;
        team.take(slug, part, &[]).await.unwrap();
        team.end(&turn, &format!("I take the {part}.")).await;
    }
    let mixer = team.begin("mixer").await;
    team.runs("mixer", &mixer).await;
    let drums = team.begin("drums").await;
    let turns = team.turns().await;
    team.say("drums", "@mixer it is 92 BPM now.").await.unwrap();
    team.say("drums", "@mixer how loud is the kick?")
        .await
        .unwrap();
    assert_eq!(team.queue().await, ["mixer reply"]);

    // The end of a turn leaves teammates to a turn of their own; its next step takes them in.
    assert!(team.hears("mixer", true).await.is_empty());
    let heard = team.hears("mixer", false).await;
    assert_eq!(heard.len(), 1);
    assert!(wakes::is_from_teammates(&heard[0]), "{heard:?}");
    assert!(
        heard[0]
            .ends_with("@drums: @mixer it is 92 BPM now.\n\n@drums: @mixer how loud is the kick?"),
        "{heard:?}"
    );
    assert!(team.queue().await.is_empty());
    assert_eq!(team.turns().await, turns, "no turn was taken for it");

    // Whoever asked and still works gets the answer.
    team.end(&mixer, "Mixed at 92 BPM, kick at -6 dB.").await;
    assert_eq!(team.queue().await, ["drums reply"]);
    team.end(&drums, "Kick doubled.").await;
    assert!(!wakes::is_from_teammates("Keep it slow"));
}

#[tokio::test]
async fn a_small_question_gets_one_answer_and_no_summary() {
    let team = Team::new().await;
    team.post("What tempo is this?").await;
    team.hear(&["drums"]).await;
    team.turn("drums", "120 BPM.").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");

    // One bot that did all the work reports itself.
    team.post("Make it 90").await;
    team.hear(&["drums"]).await;
    let turn = team.begin("drums").await;
    team.take("drums", "Tempo", &[]).await.unwrap();
    team.end(&turn, "On it.").await;
    team.turn("drums", "Now 90 BPM.").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");
}

#[tokio::test]
async fn a_message_nobody_takes_goes_to_the_lead_once() {
    let team = Team::new().await;
    team.post("Design a cover").await;
    team.hear(&[]).await;
    assert_eq!(team.queue().await, ["main lead"]);
    team.turn("main", "Nobody here draws covers.").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");

    team.post("And a video?").await;
    team.hear(&["mixer"]).await;
    team.turn("mixer", "[NO_REPLY]").await;
    assert_eq!(team.queue().await, ["main lead"]);
}

#[tokio::test]
async fn a_named_bot_is_the_only_one_woken_and_answers_reach_the_one_who_asked() {
    let team = Team::new().await;
    let post = team.post("@drums which kit is this?").await;
    assert_eq!(post.deliveries.len(), 1);
    assert_eq!(team.queue().await, ["drums reply"]);
    team.turn("drums", "@mixer did you swap the kit?").await;
    assert_eq!(team.queue().await, ["mixer reply"]);
    team.turn("mixer", "Yes, to the 808.").await;
    assert_eq!(
        team.queue().await,
        ["drums reply"],
        "the asker reads the answer"
    );
    team.turn("drums", "It is the 808.").await;
    // Mixer asked for nothing more, but has no finished part either: it may stay silent.
    team.turn("mixer", "[NO_REPLY]").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");
}

#[tokio::test]
async fn a_question_for_the_operator_parks_one_part_and_the_answer_resumes_it() {
    let team = Team::new().await;
    team.post("New verse and a new beat").await;
    team.hear(&["lyrics", "drums"]).await;
    let turn = team.begin("lyrics").await;
    team.take("lyrics", "Verse", &[]).await.unwrap();
    team.end(&turn, "I write the verse.").await;
    let turn = team.begin("drums").await;
    team.take("drums", "Beat", &[]).await.unwrap();
    team.end(&turn, "I do the beat.").await;

    team.turn("lyrics", "@operator Vietnamese or English?")
        .await;
    assert_eq!(team.queue().await, ["drums work"], "other parts go on");
    team.turn("drums", "Beat done.").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "open");
    assert_eq!(
        team.parts().await,
        ["Verse: lyrics needs_you", "Beat: drums completed"]
    );

    team.post("Vietnamese").await;
    assert_eq!(team.queue().await, ["lyrics note"]);
    team.hear(&[]).await;
    team.turn("lyrics", "The verse is in.").await;
    assert_eq!(team.queue().await, ["main close"]);
}

#[tokio::test]
async fn a_failed_part_is_tried_again_then_moves_on_then_waits_for_the_operator() {
    let team = Team::new().await;
    team.post("Fix the rhythm").await;
    team.hear(&["lyrics"]).await;
    let turn = team.begin("lyrics").await;
    team.take("lyrics", "Drum rhythm", &[]).await.unwrap();
    team.end(&turn, "I take it.").await;
    team.fail("lyrics", "model unavailable").await;
    assert_eq!(team.queue().await, ["lyrics work"], "the same bot first");
    assert_eq!(team.at_work().await, ["lyrics retrying"]);
    assert_eq!(team.parts().await, ["Drum rhythm: lyrics in_progress"]);
    let queue = conversation_queue(&team, "lyrics").await;
    assert!(
        team.store
            .claim_next_pending(&queue)
            .await
            .unwrap()
            .is_none(),
        "not at once"
    );
    team.fail("lyrics", "model unavailable").await;
    assert_eq!(
        team.notes().await,
        [
            "@lyrics was cut off and tries again: model unavailable",
            "@lyrics could not finish this: model unavailable"
        ]
    );
    assert!(team.queue().await.is_empty(), "nobody is picked yet");
    assert_eq!(team.state().await, "open");
    team.hand_over("drums").await;
    assert_eq!(team.queue().await, ["drums work"]);
    assert_eq!(team.parts().await, ["Drum rhythm: drums in_progress"]);
    team.fail("drums", "model unavailable").await;
    team.fail("drums", "model unavailable").await;
    assert!(team.queue().await.is_empty());
    assert!(parts::ownerless(&team.pool).await.unwrap().is_empty());
    assert_eq!(team.parts().await, ["Drum rhythm: drums needs_you"]);
    assert_eq!(
        team.last_post().await,
        "\"Drum rhythm\" is not finished: model unavailable"
    );
}

async fn conversation_queue(team: &Team, slug: &str) -> String {
    sqlx::query_scalar(
        "SELECT a.queue_key FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
         WHERE w.bot_id=? ORDER BY w.rowid DESC LIMIT 1",
    )
    .bind(&team.bots[slug])
    .fetch_one(team.pool.as_ref())
    .await
    .unwrap()
}

#[tokio::test]
async fn a_second_try_that_works_leaves_no_trace_of_the_failure() {
    let team = Team::new().await;
    team.post("Fix the rhythm").await;
    team.hear(&["drums"]).await;
    // Every kind of turn has a second try, not only the work itself.
    team.fail("drums", "stream error").await;
    assert_eq!(team.queue().await, ["drums take"]);
    let turn = team.begin("drums").await;
    team.take("drums", "Drum rhythm", &[]).await.unwrap();
    team.end(&turn, "I take it.").await;
    team.fail("drums", "stream error").await;
    sqlx::query(
        "UPDATE agent_messages SET not_before='2026-01-01T00:00:00+00:00' WHERE state='pending'",
    )
    .execute(team.pool.as_ref())
    .await
    .unwrap();
    let queue = conversation_queue(&team, "drums").await;
    let due = team
        .store
        .claim_next_pending(&queue)
        .await
        .unwrap()
        .unwrap();
    team.end(&due.id, "The rhythm is fixed.").await;
    assert_eq!(team.parts().await, ["Drum rhythm: drums completed"]);
    assert_eq!(team.state().await, "done");
    let view = team.groups.get("operator", &team.group, None, 50).await;
    assert!(
        view.unwrap()
            .messages
            .iter()
            .all(|post| post.deliveries.iter().all(|sent| sent.error.is_none())),
        "nothing says it failed"
    );
}

#[tokio::test]
async fn an_error_that_would_repeat_moves_the_part_on_at_once() {
    let team = Team::new().await;
    team.post("Fix the rhythm").await;
    team.hear(&["lyrics"]).await;
    let turn = team.begin("lyrics").await;
    team.take("lyrics", "Drum rhythm", &[]).await.unwrap();
    team.end(&turn, "I take it.").await;
    team.fail_turn("lyrics", "not signed in", false).await;
    assert!(team.queue().await.is_empty());
    team.hand_over("drums").await;
    assert_eq!(team.queue().await, ["drums work"]);
}

#[tokio::test]
async fn a_bot_that_waits_to_try_again_holds_nobody_up() {
    let team = Team::new().await;
    team.post("Words and beat").await;
    team.hear(&["lyrics", "drums"]).await;
    assert_eq!(team.queue().await, ["lyrics take"]);
    team.fail("lyrics", "stream error").await;
    assert_eq!(team.queue().await, ["lyrics take", "drums take"]);
    assert_eq!(team.state().await, "open");
}

#[tokio::test]
async fn a_turn_the_operator_stopped_takes_no_part_in_the_next_round() {
    let team = Team::new().await;
    team.post("Words and beat").await;
    team.hear(&["lyrics", "drums"]).await;
    let turn = team.begin("lyrics").await;
    sqlx::query("INSERT INTO peer_inbox_runs(message_id,run_id) VALUES(?,'old')")
        .bind(&turn)
        .execute(team.pool.as_ref())
        .await
        .unwrap();
    let new = |title| parts::check_new(&team.pool, &team.group, Some("old"), title, &[]);
    let round = new("Words").await.unwrap();
    // The stop and the next message come while the card is being made.
    team.groups.stop(&team.group).await.unwrap();
    team.post("Try again").await;
    let card = team.card("lyrics", "Words").await.unwrap();
    for refused in [
        parts::add(&team.pool, &round, &card, &[]).await.err(),
        new("Chords").await.err(),
    ] {
        let refused = refused.expect("the round is over").to_string();
        assert!(refused.contains("stopped this work"), "{refused}");
    }
    assert!(team.parts().await.is_empty());
}

#[tokio::test]
async fn the_others_learn_who_could_not_take_part() {
    let team = Team::new().await;
    team.post("Words and beat").await;
    team.hear(&["mixer", "drums"]).await;
    team.fail("mixer", "usage limit reached").await;
    let turn = team.begin("drums").await;
    assert!(
        !team.prompt(&turn).await.contains("Could not take part"),
        "it tries again"
    );
    team.fail("mixer", "usage limit reached").await;
    let input = team.prompt(&turn).await;
    assert!(
        input.contains("Could not take part: @mixer (usage limit reached)"),
        "{input}"
    );
}

#[tokio::test]
async fn a_part_finished_on_the_board_is_not_tried_again() {
    let team = Team::new().await;
    team.post("Fix the rhythm").await;
    team.hear(&["drums"]).await;
    let turn = team.begin("drums").await;
    let part = team.take("drums", "Drum rhythm", &[]).await.unwrap();
    team.end(&turn, "I take it.").await;
    team.fail("drums", "stream error").await;
    assert_eq!(team.queue().await, ["drums work"]);
    sqlx::query("UPDATE bot_tasks SET status='completed',completed_at=updated_at WHERE id=?")
        .bind(&part)
        .execute(team.pool.as_ref())
        .await
        .unwrap();
    tick(&team.store).await.unwrap();
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "done");
}

#[tokio::test]
async fn a_group_out_of_turns_says_so_when_the_lead_cannot() {
    let team = Team::new().await;
    team.post("@drums start").await;
    for n in 0..MAX_TURNS {
        let (bot, mate) = if n % 2 == 0 {
            ("drums", "mixer")
        } else {
            ("mixer", "drums")
        };
        team.turn(bot, &format!("@{mate} question {n}")).await;
    }
    team.fail("main", "stream error").await;
    assert_eq!(team.queue().await, ["main pause"]);
    team.fail("main", "stream error").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "paused");
    assert_eq!(
        team.last_post().await,
        "Stopped after 24 turns. Send a message to go on."
    );
}

#[tokio::test]
async fn a_paused_bot_is_passed_over_and_its_queued_part_moves_on() {
    let team = Team::new().await;
    team.post("Beat please").await;
    team.hear(&["drums"]).await;
    let turn = team.begin("drums").await;
    team.take("drums", "Beat", &[]).await.unwrap();
    team.end(&turn, "I take it.").await;
    sqlx::query("UPDATE bots SET inbox_enabled=0 WHERE slug='drums'")
        .execute(team.pool.as_ref())
        .await
        .unwrap();
    tick(&team.store).await.unwrap();
    team.hand_over("mixer").await;
    assert_eq!(team.parts().await, ["Beat: mixer in_progress"]);
    assert_eq!(team.queue().await, ["mixer work"]);
}

#[tokio::test]
async fn turns_run_out_then_the_lead_asks_and_a_message_goes_on() {
    let team = Team::new().await;
    team.post("@drums start").await;
    for n in 0..MAX_TURNS {
        let (bot, mate) = if n % 2 == 0 {
            ("drums", "mixer")
        } else {
            ("mixer", "drums")
        };
        team.turn(bot, &format!("@{mate} question {n}")).await;
    }
    assert_eq!(team.queue().await, ["main pause"]);
    assert_eq!(team.state().await, "paused");
    team.turn("main", "The beat is not finished. Go on?").await;
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "paused");

    team.post("@drums go on").await;
    assert_eq!(team.state().await, "open");
    assert_eq!(team.queue().await, ["drums reply"]);
}

#[tokio::test]
async fn stop_ends_every_turn_and_the_next_message_starts_afresh() {
    let team = Team::new().await;
    team.post("Verse and beat").await;
    team.hear(&["lyrics", "drums", "mixer"]).await;
    let turn = team.begin("lyrics").await;
    team.take("lyrics", "Verse", &[]).await.unwrap();
    team.end(&turn, "Mine.").await;
    let running = team.begin("lyrics").await;
    team.groups.stop(&team.group).await.unwrap();
    assert!(team.queue().await.is_empty());
    assert_eq!(team.state().await, "stopped");
    assert_eq!(team.parts().await, ["Verse: lyrics todo"]);
    // A turn that ends after the stop posts nothing and starts nothing.
    team.end(&running, "Here is the verse. @drums go").await;
    tick(&team.store).await.unwrap();
    assert!(team.queue().await.is_empty());
    assert_eq!(team.last_post().await, "Mine.");
    // Nor may it list more work.
    assert!(team.take("lyrics", "Bridge", &[]).await.is_err());

    team.post("@lyrics just the verse").await;
    assert_eq!(team.queue().await, ["lyrics reply"]);
    assert_eq!(team.state().await, "open");
}

#[tokio::test]
async fn an_owner_going_on_later_and_a_new_message_reach_only_whom_they_concern() {
    let team = Team::new().await;
    team.post("Beat please").await;
    team.hear(&["drums"]).await;
    let turn = team.begin("drums").await;
    team.take("drums", "Beat", &[]).await.unwrap();
    team.end(&turn, "Mine.").await;
    let running = team.begin("drums").await;
    // The operator writes while drums works: drums gets it, and the quick read may add others.
    team.post("Keep it slow, and write a verse").await;
    assert_eq!(team.queue().await, ["drums note"]);
    team.hear(&["drums", "lyrics"]).await;
    assert_eq!(team.queue().await, ["drums note", "lyrics take"]);

    // The running turn takes it in at its next step.
    team.runs("drums", &running).await;
    assert_eq!(
        team.hears("drums", false).await,
        ["Keep it slow, and write a verse"]
    );
    assert_eq!(team.queue().await, ["lyrics take"]);
    team.end(&running, "Slow beat done.").await;
    assert_eq!(team.parts().await, ["Beat: drums completed"]);
}

#[tokio::test]
async fn a_turn_carries_the_operators_words_and_nobody_elses() {
    let team = Team::new().await;
    let first = team.post("From now on write verses in Vietnamese").await;
    team.hear(&["lyrics"]).await;
    team.turn("lyrics", "@drums from now on play loud").await;
    team.post("And keep it slow").await;
    let turn = team.begin("drums").await;
    let chat = wakes::conversation_id(&team.group, &team.bots["drums"]);
    let words: Vec<_> = wakes::operator_words(&team.pool, &chat, "request")
        .await
        .unwrap()
        .into_iter()
        .map(|said| (said.id, said.text, said.conversation_id))
        .collect();
    assert_eq!(
        words,
        [
            // The newest goes by the request ID the bot reads.
            ("request".into(), "And keep it slow".into(), chat.clone()),
            (
                first.id,
                "From now on write verses in Vietnamese".into(),
                chat.clone()
            ),
        ]
    );
    team.end(&turn, "[NO_REPLY]").await;
    assert!(wakes::operator_words(&team.pool, &chat, "request")
        .await
        .unwrap()
        .is_empty());
}
