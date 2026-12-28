//! Public routing details only. Never include instructions or provider settings.
use rushdino_common::Result;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

#[derive(Serialize, sqlx::FromRow)]
struct Teammate {
    bot_id: String,
    slug: String,
    display_name: String,
    team_role: Option<String>,
    description: String,
    skills: Option<String>,
}

pub(crate) async fn search_teammates(
    pool: &SqlitePool,
    actor: &str,
    group: Option<&str>,
    channel: Option<&str>,
    query: &str,
    offset: usize,
) -> Result<Value> {
    let actor = rushdino_common::bot_identity::resolve(pool, actor).await?;
    // Check both sides of group membership in the same snapshot. A removal
    // during a running task must take effect on its next directory lookup.
    let bots: Vec<Teammate> = sqlx::query_as(
        "WITH eligible AS (
            SELECT b.id AS bot_id, b.slug, b.display_name, b.team_role, b.description, b.skills
            FROM bots b WHERE (b.inbox_enabled AND NOT EXISTS (
                SELECT 1 FROM auto_pause WHERE item_kind='agent' AND item_id=b.id AND paused_reason IS NOT NULL
            )) AND (?2 IS NULL OR EXISTS (
                SELECT 1 FROM group_members WHERE group_id=?2 AND bot_id=b.id
            )) AND (?3 IS NULL OR EXISTS (
                SELECT 1 FROM channel_seats s JOIN channels c ON c.id=s.channel_id
                WHERE s.channel_id=?3 AND s.bot_id=b.id AND s.role IN ('lead','member') AND c.state='active'
            ))
         )
         SELECT * FROM eligible WHERE bot_id <> ?1
            AND EXISTS (SELECT 1 FROM eligible WHERE bot_id=?1) ORDER BY slug",
    )
    .bind(actor)
    .bind(group)
    .bind(channel)
    .fetch_all(pool)
    .await?;
    const PAGE: usize = 5;
    let query = query.trim().to_lowercase();
    let words: Vec<_> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(24)
        .collect();
    let mut ranked = Vec::new();
    for bot in &bots {
        let name = bot.display_name.to_lowercase();
        let role = bot.team_role.as_deref().unwrap_or_default().to_lowercase();
        let skills = bot.skills.as_deref().unwrap_or_default().to_lowercase();
        let description = bot.description.to_lowercase();
        let mut score = 0;
        for word in &words {
            if role.contains(word) || skills.contains(word) {
                score += 3;
            } else if name.contains(word) || bot.slug.contains(word) || description.contains(word) {
                score += 1;
            }
        }
        if !query.is_empty() && (name == query || bot.slug == query) {
            score += 100;
        }
        if words.is_empty() || score > 0 {
            ranked.push((score, bot));
        }
    }
    // Preserve slug order for equal scores. The page cursor never changes eligibility.
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut result = if ranked.is_empty() && !bots.is_empty() {
        let alternatives: Vec<_> = bots
            .iter()
            .skip(offset)
            .take(PAGE)
            .map(|bot| {
                let name = if bot.display_name.is_empty() {
                    &bot.slug
                } else {
                    &bot.display_name
                };
                json!({"bot_id":bot.bot_id, "display_name":name, "team_role":bot.team_role})
            })
            .collect();
        json!({"items":[], "alternatives": alternatives, "eligible_count":bots.len(),
            "hint":"No keyword match. Consider these roles or search with translated terms."})
    } else {
        let items: Vec<_> = ranked
            .iter()
            .skip(offset)
            .take(PAGE)
            .map(|(_, bot)| bot)
            .collect();
        json!({"items":items})
    };
    let count = if ranked.is_empty() {
        bots.len()
    } else {
        ranked.len()
    };
    if offset.saturating_add(PAGE) < count {
        result["next_offset"] = json!(offset + PAGE);
    }
    Ok(result)
}
