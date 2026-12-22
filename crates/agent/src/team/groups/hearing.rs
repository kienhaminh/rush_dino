//! Who in a group should act on a message, so the others stay silent without a turn of their
//! own. Jev scores every member's role against it in one call. Without Jev a short, tool-free
//! model call picks them, and when that cannot run either, members whose profile shares words
//! with the message.
use std::{collections::HashSet, sync::Arc, time::Duration};

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{
    types::{ChatRequest, CliSandbox, ThinkingLevel},
    ModelTier,
};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use super::{
    parts,
    rounds::{self, AVAILABLE, MAX_SPEAKERS},
    wakes::GROUP_SENDER,
};
use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    agent_message_store::AgentMessageStore,
    background_model::BackgroundModels,
    jev::{GroupFit, JevClient},
    tracing::{traced, Purpose, SpanOpener},
    usage_metrics_store::UsageMetricsStore,
};

const PROMPT: &str = include_str!("../../../../catalog/prompts/jobs/group-hearing.md");
/// How long Jev may take before the model call decides.
const JEV_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the model call may take before the word match decides.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The score from which Jev's answer is a yes.
const YES: f64 = 0.5;
/// Messages before this one the read sees.
const RECENT: i64 = 8;

/// A member that can take a turn now.
#[derive(Debug, Clone)]
pub(super) struct Listener {
    pub id: String,
    pub slug: String,
    pub is_lead: bool,
    profile: String,
    role: String,
}

pub(super) fn clip(text: &str, limit: usize) -> String {
    let mut chars = text.trim().chars();
    let clipped: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect()
}

/// Members sharing words with `text`, most shared first.
pub(super) fn by_words(text: &str, members: &[Listener]) -> Vec<String> {
    let asked = words(text);
    let mut ranked: Vec<(usize, &Listener)> = members
        .iter()
        .map(|member| (asked.intersection(&words(&member.profile)).count(), member))
        .filter(|(shared, _)| *shared > 0)
        .collect();
    ranked.sort_by_key(|(shared, _)| std::cmp::Reverse(*shared));
    ranked
        .into_iter()
        .map(|(_, member)| member.id.clone())
        .collect()
}

pub(super) async fn members(conn: &mut SqliteConnection, group: &str) -> Result<Vec<Listener>> {
    Ok(sqlx::query(&format!(
        "SELECT b.id,b.slug,b.id=g.lead AS is_lead,COALESCE(b.description,'') AS description, \
           COALESCE(b.display_name,'')||' '||b.slug||' '||COALESCE(b.description,'')||' '|| \
           COALESCE(b.claim_tags,'')||' '||COALESCE(b.rules,'') AS profile \
         FROM group_members m JOIN group_chats g ON g.id=m.group_id JOIN bots b ON b.id=m.bot_id \
         WHERE m.group_id=? AND {AVAILABLE} ORDER BY b.slug"
    ))
    .bind(group)
    .fetch_all(conn)
    .await?
    .into_iter()
    .map(|row| Listener {
        id: row.get("id"),
        slug: row.get("slug"),
        is_lead: row.get("is_lead"),
        profile: row.get("profile"),
        role: clip(&row.get::<String, _>("description"), 400),
    })
    .collect())
}

/// Posts nobody has been picked for yet, as (round, post).
pub(crate) async fn waiting(pool: &SqlitePool) -> Result<Vec<(String, String)>> {
    Ok(
        sqlx::query_as("SELECT id,hearing_id FROM group_rounds WHERE hearing_id IS NOT NULL")
            .fetch_all(pool)
            .await?,
    )
}

/// What the quick read runs on.
pub(crate) struct Listening {
    pub jev: Option<Arc<JevClient>>,
    pub models: Option<BackgroundModels>,
    pub agents: Arc<AgentManager>,
    pub usage: UsageMetricsStore,
    pub spans: SpanOpener,
}

/// Picks who speaks about `post`, best fit first, and lines them up.
pub(crate) async fn listen(
    store: &AgentMessageStore,
    reader: &Listening,
    round: &str,
    post: &str,
) -> Result<()> {
    let mut conn = store.pool().acquire().await?;
    let row = sqlx::query("SELECT group_id,author,body FROM group_messages WHERE id=?")
        .bind(post)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("group message {post}")))?;
    let group: String = row.get("group_id");
    let author: String = row.get("author");
    let body: String = row.get("body");
    let mut present = members(&mut conn, &group).await?;
    present.retain(|member| member.id != author);
    let picked = if present.len() <= 1 {
        present.iter().map(|member| member.id.clone()).collect()
    } else {
        let input = input(&mut conn, &group, round, post, &body, &present).await?;
        drop(conn);
        pick(reader, &group, &present, input, &body).await
    };
    rounds::heard(store, round, post, &picked).await
}

/// Finds another owner for a part whose bot could not finish it.
pub(crate) async fn reassign(
    store: &AgentMessageStore,
    reader: &Listening,
    task: &str,
) -> Result<()> {
    let mut conn = store.pool().acquire().await?;
    let Some(part) = parts::dropped(&mut conn, task).await? else {
        return Ok(());
    };
    let others = parts::untried(&mut conn, &part.group, task).await?;
    drop(conn);
    let text = format!("{}\n{}", part.title, part.description);
    let picked = if others.len() <= 1 {
        Vec::new()
    } else {
        let input = json!({"message": clip(&text, 6000), "members": roles(&others), "open_parts": [], "recent": []});
        pick(reader, &part.group, &others, input, &text).await
    };
    let next = picked.first().or_else(|| {
        others
            .iter()
            .find(|member| member.is_lead)
            .or_else(|| others.first())
            .map(|member| &member.id)
    });
    parts::give(store, task, next.map(String::as_str)).await
}

/// The members `text` is for, best fit first. `input` is what the readers see of it.
async fn pick(
    reader: &Listening,
    group: &str,
    members: &[Listener],
    input: Value,
    text: &str,
) -> Vec<String> {
    if let Some(jev) = &reader.jev {
        let scored = jev.judge_group_message(input.clone(), members.len());
        match tokio::time::timeout(JEV_TIMEOUT, scored).await {
            Ok(Ok(fit)) => return fitting(&fit, members),
            Ok(Err(error)) => {
                tracing::warn!(%error, %group, "Jev could not read a group message; asking a model");
            }
            Err(_) => tracing::warn!(%group, "Jev timed out on a group message; asking a model"),
        }
    }
    match tokio::time::timeout(TIMEOUT, read(reader, group, members, input)).await {
        Ok(Ok(picked)) => picked,
        outcome => {
            let error = match outcome {
                Ok(Err(error)) => error.to_string(),
                _ => "timed out".to_owned(),
            };
            tracing::warn!(%error, %group, "group quick read failed; matching words instead");
            by_words(text, members)
        }
    }
}

/// The members Jev says yes to, best first, and only the best when one of them can do it all.
fn fitting(fit: &GroupFit, members: &[Listener]) -> Vec<String> {
    let mut ranked: Vec<(f64, &Listener)> = fit
        .members
        .iter()
        .copied()
        .zip(members)
        .filter(|(score, _)| *score >= YES)
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    ranked.truncate(if fit.several >= YES { MAX_SPEAKERS } else { 1 });
    ranked
        .into_iter()
        .map(|(_, member)| member.id.clone())
        .collect()
}

fn roles(members: &[Listener]) -> Vec<Value> {
    members
        .iter()
        .map(|member| json!({"slug": member.slug, "role": member.role, "lead": member.is_lead}))
        .collect()
}

async fn input(
    conn: &mut SqliteConnection,
    group: &str,
    round: &str,
    post: &str,
    body: &str,
    members: &[Listener],
) -> Result<Value> {
    let recent: Vec<Value> = sqlx::query(
        "SELECT COALESCE(b.slug,p.author) AS author,p.body FROM group_messages p LEFT JOIN bots b ON b.id=p.author \
         WHERE p.group_id=?1 AND p.author<>?4 AND p.seq<(SELECT seq FROM group_messages WHERE id=?2) \
         ORDER BY p.seq DESC LIMIT ?3",
    )
    .bind(group)
    .bind(post)
    .bind(RECENT)
    .bind(GROUP_SENDER)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .rev()
    .map(|row| {
        json!({"from": row.get::<String, _>("author"), "text": clip(&row.get::<String, _>("body"), 400)})
    })
    .collect();
    let parts: Vec<Value> = parts::list(conn, round)
        .await?
        .iter()
        .filter(|part| part.status != "completed")
        .map(|part| json!({"title": part.title, "owner": part.owner_slug}))
        .collect();
    Ok(json!({
        "message": clip(body, 6000),
        "members": roles(members),
        "open_parts": parts,
        "recent": recent,
    }))
}

async fn read(
    reader: &Listening,
    group: &str,
    members: &[Listener],
    input: Value,
) -> Result<Vec<String>> {
    let models = reader
        .models
        .as_ref()
        .ok_or_else(|| AppError::Provider("no background model".into()))?;
    // The lead's account, on its cheapest capable model.
    let lead = members
        .iter()
        .find(|member| member.is_lead)
        .and_then(|member| reader.agents.get(&member.id))
        .unwrap_or_else(|| reader.agents.get_main());
    let choice = models
        .available_for_bot(&AgentTemplate {
            model: None,
            model_tier: Some(ModelTier::Fast.as_str().to_owned()),
            ..lead
        })
        .await?;
    if !choice.provider.supports_isolated_no_tools() {
        return Err(AppError::Provider(
            "this model cannot run without tools".into(),
        ));
    }
    let request = ChatRequest {
        model: Some(choice.model.clone()),
        messages: vec![
            Message::new(Uuid::new_v4().to_string(), Role::System, PROMPT),
            Message::new(Uuid::new_v4().to_string(), Role::User, input.to_string()),
        ],
        temperature: Some(0.0),
        max_tokens: Some(200),
        thinking_level: Some(ThinkingLevel::Off),
        cli_sandbox: CliSandbox::ChannelRestricted,
        ..Default::default()
    };
    let response = traced::chat(
        &choice.provider,
        request,
        Purpose::GroupHearing,
        Some(&reader.spans),
    )
    .await?;
    crate::engine::persist_usage_metric_from_execution(
        &reader.usage,
        &format!("group:{group}"),
        &response,
        &choice.trace_identity(),
    )
    .await;
    picked(&response.content, members)
        .ok_or_else(|| AppError::Provider("the quick read named no members".into()))
}

/// Reads `{"members": ["slug", …]}` from the answer, or `None` when the answer is not that.
fn picked(answer: &str, members: &[Listener]) -> Option<Vec<String>> {
    let value: Value =
        serde_json::from_str(answer.get(answer.find('{')?..=answer.rfind('}')?)?).ok()?;
    let mut out: Vec<String> = Vec::new();
    for name in value.get("members")?.as_array()? {
        let name = name.as_str()?.trim_start_matches('@');
        let Some(member) = members
            .iter()
            .find(|m| m.slug.eq_ignore_ascii_case(name) || m.id == name)
        else {
            continue;
        };
        if out.len() < MAX_SPEAKERS && !out.contains(&member.id) {
            out.push(member.id.clone());
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(slug: &str, profile: &str) -> Listener {
        Listener {
            id: format!("id-{slug}"),
            slug: slug.into(),
            is_lead: false,
            profile: profile.into(),
            role: profile.into(),
        }
    }

    #[test]
    fn the_answer_names_known_members_once_in_its_order() {
        let members = [member("lyrics", ""), member("drums", ""), member("art", "")];
        assert_eq!(
            picked(
                "Sure: {\"members\": [\"@drums\", \"lyrics\", \"drums\", \"nobody\"]}",
                &members
            ),
            Some(vec!["id-drums".to_owned(), "id-lyrics".to_owned()])
        );
        assert_eq!(picked("{\"members\": []}", &members), Some(vec![]));
        assert_eq!(picked("drums", &members), None);
    }

    #[test]
    fn jev_picks_the_best_member_and_more_only_for_split_work() {
        let members = [member("lyrics", ""), member("drums", ""), member("art", "")];
        let fit = |several, scores: [f64; 3]| GroupFit {
            several,
            members: scores.to_vec(),
        };
        assert_eq!(
            fitting(&fit(0.9, [0.7, 0.8, 0.2]), &members),
            ["id-drums", "id-lyrics"]
        );
        assert_eq!(fitting(&fit(0.1, [0.7, 0.8, 0.2]), &members), ["id-drums"]);
        assert!(fitting(&fit(0.9, [0.1, 0.2, 0.3]), &members).is_empty());
    }

    #[test]
    fn words_rank_members_and_leave_out_the_unrelated() {
        let members = [
            member("lyrics", "Writes lyrics and song text"),
            member("drums", "Drum patterns, rhythm and lyrics timing"),
            member("art", "Covers"),
        ];
        assert_eq!(
            by_words("new drum rhythm, then lyrics", &members),
            ["id-drums", "id-lyrics"]
        );
        assert!(by_words("viết lời", &members).is_empty());
    }
}
