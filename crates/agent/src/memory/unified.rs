//! Trusted callers resolve scopes before recall. A model never supplies a raw scope key.
use rushdino_common::{AppError, Result};
use serde::Serialize;
use sqlx::SqlitePool;

use super::scope::RecallScopes;

#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
pub struct MemoryItem {
    pub id: String,
    pub version: i64,
    pub scope: String,
    pub content: String,
    pub kind: String,
    pub attribute: String,
    pub updated_at: String,
    pub provenance: String,
    pub owner: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

/// Cross-scope lesson list for the authenticated operator's memory view only.
pub async fn operator_lessons(pool: &SqlitePool) -> Result<Vec<MemoryItem>> {
    Ok(
        sqlx::query_as("SELECT * FROM memory_items WHERE kind='lesson' ORDER BY updated_at,id")
            .fetch_all(pool)
            .await?,
    )
}

pub async fn turn_scopes(
    pool: &SqlitePool,
    actor: &str,
    mission: Option<&str>,
    conversation: &str,
    personal: bool,
) -> Vec<String> {
    if !personal {
        return vec![];
    }
    if conversation.starts_with("group:") {
        let Some(group) = crate::groups::wakes::group_of_conversation(conversation) else {
            return vec![];
        };
        if conversation != crate::groups::wakes::conversation_id(group, actor)
            || !group_member(pool, group, actor).await.unwrap_or(false)
        {
            return vec![];
        }
        return vec![format!("conversation:group:{group}")];
    }
    let mut scopes =
        RecallScopes::for_turn_with_conversation(pool, actor, mission, Some(conversation))
            .await
            .keys();
    if !conversation.is_empty() {
        scopes.push(format!("conversation:{conversation}"));
    }
    scopes
}

async fn group_member<'a>(
    db: impl sqlx::SqliteExecutor<'a>,
    group: &str,
    actor: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM group_members WHERE group_id=? AND bot_id=?)",
    )
    .bind(group)
    .bind(actor)
    .fetch_one(db)
    .await?)
}

/// Dependencies come from the executing turn, never from the caller's query.
#[derive(Clone, Copy, Default)]
pub(crate) struct RecallEnvironment<'a> {
    model: &'a str,
    tools: Option<&'a crate::tool_registry::SessionToolContext>,
}

impl<'a> RecallEnvironment<'a> {
    pub(crate) fn new(model: &'a str, tools: &'a crate::tool_registry::SessionToolContext) -> Self {
        Self {
            model,
            tools: Some(tools),
        }
    }

    fn names(self) -> String {
        serde_json::json!(self
            .tools
            .map(|t| t.memory_tool_names())
            .unwrap_or_default())
        .to_string()
    }
}

/// Semantic filtering is independent of word overlap. Local search still
/// handles group instructions, overflow selection and offline recall.
pub(crate) async fn relevant(
    pool: &SqlitePool,
    scopes: &[String],
    query: &str,
    limit: usize,
    jev: Option<&crate::jev::JevClient>,
    board: bool,
    env: RecallEnvironment<'_>,
) -> Result<Vec<MemoryItem>> {
    let lexical = recall_query(query);
    let mut candidates =
        search_items(pool, scopes, &lexical, 32, Some(env), SearchKind::Automatic).await?;
    if let Some(client) = jev {
        let batch = shortlist(pool, scopes, &candidates, board, env).await?;
        if !batch.is_empty() {
            let texts = batch
                .iter()
                .map(|item| format!("{}. {}", item.attribute, item.content))
                .collect::<Vec<_>>();
            let scores = client.rank_memory(query, &texts).await;
            // Re-read after the external call, even on timeout. An edit, forget
            // or change of scope must invalidate the earlier snapshot.
            candidates =
                search_items(pool, scopes, &lexical, 32, Some(env), SearchKind::Automatic).await?;
            if let Ok(scores) = scores {
                let current = shortlist(pool, scopes, &candidates, board, env).await?;
                let mut ranked: Vec<_> = scores
                    .into_iter()
                    .zip(batch)
                    .filter(|(score, item)| {
                        *score >= crate::jev::MEMORY_THRESHOLD && current.contains(item)
                    })
                    .collect();
                ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
                // Group directions stay local even when ranking is enabled.
                let mut result: Vec<_> = local(candidates, query, 32)
                    .into_iter()
                    .filter(|i| i.provenance.starts_with("operator:group:"))
                    .collect();
                result.extend(ranked.into_iter().map(|(_, item)| item));
                result.truncate(limit);
                return Ok(result);
            }
        }
    }
    Ok(local(candidates, query, limit))
}

pub(super) async fn shortlist(
    pool: &SqlitePool,
    scopes: &[String],
    hits: &[MemoryItem],
    board: bool,
    env: RecallEnvironment<'_>,
) -> Result<Vec<MemoryItem>> {
    use crate::jev::MEMORY_BATCH;
    let max_chars = if board { 480 } else { 600 };
    let keys = serde_json::to_string(scopes).map_err(|e| AppError::Validation(e.to_string()))?;
    // Filter before LIMIT so pins and other bots cannot crowd out eligible notes.
    const ELIGIBLE: &str =
        "SELECT * FROM memory_items WHERE scope IN (SELECT value FROM json_each(?))
         AND kind <> 'pin' AND provenance NOT GLOB 'operator:group:*'
         AND (model_id IS NULL OR model_id=?)
         AND (tool_name IS NULL OR tool_name IN (SELECT value FROM json_each(?)))
         AND length(content) <= ?";
    let tools = env.names();
    let recent = sqlx::query_as::<_, MemoryItem>(&format!(
        "{ELIGIBLE} ORDER BY updated_at DESC, id, kind LIMIT ?"
    ))
    .bind(&keys)
    .bind(env.model)
    .bind(&tools)
    .bind(max_chars)
    .bind((MEMORY_BATCH + 1) as i64)
    .fetch_all(pool)
    .await?;
    // Bound long inputs as well as the number of questions. Above the budget,
    // keep lexical hits first, then mix distinct topics and recent notes.
    const CHAR_BUDGET: usize = 16_000;
    let size = |i: &MemoryItem| i.content.chars().count() + i.attribute.chars().count() + 2;
    if recent.len() <= MEMORY_BATCH && recent.iter().map(size).sum::<usize>() <= CHAR_BUDGET {
        return Ok(recent);
    }
    // A burst of similar new notes can otherwise evict a whole older subject
    // before the semantic ranker sees it. The prefix is a sampling key only,
    // never a basis for merging, editing or deleting memories.
    let topics = sqlx::query_as::<_, MemoryItem>(&format!(
        "WITH eligible AS ({ELIGIBLE}), ranked AS (
            SELECT *,row_number() OVER (
                PARTITION BY scope,lower(coalesce(nullif(attribute,''),substr(content,1,24)))
                ORDER BY updated_at DESC,id,kind) AS position FROM eligible
         ) SELECT * FROM ranked WHERE position=1 ORDER BY updated_at DESC,id,kind LIMIT ?"
    ))
    .bind(&keys)
    .bind(env.model)
    .bind(&tools)
    .bind(max_chars)
    .bind((MEMORY_BATCH / 4) as i64)
    .fetch_all(pool)
    .await?;
    let mut remaining = CHAR_BUDGET;
    let mut batch = Vec::new();
    for item in hits.iter().chain(&topics).chain(&recent) {
        if item.kind == "pin"
            || item.provenance.starts_with("operator:group:")
            || item.content.chars().count() > max_chars as usize
            || size(item) > remaining
            || batch
                .iter()
                .any(|i: &MemoryItem| i.kind == item.kind && i.id == item.id)
        {
            continue;
        }
        remaining -= size(item);
        batch.push(item.clone());
        if batch.len() == MEMORY_BATCH {
            break;
        }
    }
    Ok(batch)
}

// unicode61 keeps crossed D distinct. Append alternatives after the original
// terms so the FTS term cap never displaces an existing search term.
pub(crate) fn recall_query(query: &str) -> String {
    let mut expanded = query.to_owned();
    for word in query.split(|c: char| !c.is_alphanumeric()) {
        let mut chars = word.chars();
        let alternate = match chars.next() {
            Some('d' | 'D') => 'đ',
            Some('đ' | 'Đ') => 'd',
            _ => continue,
        };
        expanded.push(' ');
        expanded.push(alternate);
        expanded.push_str(chars.as_str());
    }
    expanded
}

fn local(candidates: Vec<MemoryItem>, query: &str, limit: usize) -> Vec<MemoryItem> {
    let request = words(query);
    let mut ranked = Vec::new();
    let mut strongest = 0;
    for item in candidates {
        let topic = words(&item.attribute);
        let terms = if item.kind == "lesson"
            && !topic.is_empty()
            && !matches!(item.attribute.as_str(), "notes" | "rules")
        {
            topic
        } else {
            words(&item.content)
        };
        let (score, diverges) = if item.provenance.starts_with("operator:group:") {
            // Operator instructions keep their independent lexical eligibility.
            if !overlaps(&request, &terms) {
                continue;
            }
            (usize::MAX, false)
        } else {
            let evidence = topic_score(&request, &terms);
            strongest = strongest.max(evidence.0);
            evidence
        };
        if score > 0 {
            ranked.push((score, diverges, item));
        }
    }
    // A short shared name alone is weak evidence when another note also
    // matches the surrounding activity. Allow one word of variation.
    ranked.retain(|&(score, diverges, _)| {
        score >= strongest || (!diverges && score + 1 == strongest)
    });
    // Preserve the FTS order for equal scores.
    ranked.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, item)| item)
        .collect()
}

pub(super) fn words(text: &str) -> Vec<String> {
    // Match unicode61's Vietnamese vowel folding, plus crossed D. This only
    // affects candidates already returned by FTS.
    text.to_lowercase()
        .chars()
        .filter_map(|c| {
            Some(match c {
                'à' | 'á' | 'â' | 'ã' | 'ă' | 'ạ'..='ặ' => 'a',
                'è' | 'é' | 'ê' | 'ẹ'..='ệ' => 'e',
                'ì' | 'í' | 'ĩ' | 'ỉ' | 'ị' => 'i',
                'ò' | 'ó' | 'ô' | 'õ' | 'ơ' | 'ọ'..='ợ' => 'o',
                'ù' | 'ú' | 'ũ' | 'ư' | 'ụ'..='ự' => 'u',
                'ý' | 'ỳ'..='ỹ' => 'y',
                'đ' => 'd',
                '\u{300}'..='\u{303}' | '\u{306}' | '\u{309}' | '\u{31b}' | '\u{323}' => {
                    return None
                }
                other => other,
            })
        })
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

// Prefer longer contiguous evidence anywhere in the label or free text.
// Different continuations may indicate conflicting names. Reject isolated
// divergent pairs and flag longer divergent matches for comparison with peers.
fn topic_score(request: &[String], topic: &[String]) -> (usize, bool) {
    if request.len().min(topic.len()) < 2 {
        return (usize::from(overlaps(request, topic)), false);
    }
    let mut best = (0, false);
    for (i, pair) in request.windows(2).enumerate() {
        for (j, other) in topic.windows(2).enumerate() {
            if pair != other {
                continue;
            }
            let len = 2 + request[i + 2..]
                .iter()
                .zip(&topic[j + 2..])
                .take(6)
                .take_while(|(a, b)| a == b)
                .count();
            if len == 8 {
                return (len, false);
            }
            let diverges = i + len < request.len() && j + len < topic.len();
            if len == 2 && diverges {
                continue;
            }
            if len > best.0 || (len == best.0 && !diverges) {
                best = (len, diverges);
            }
        }
    }
    best
}

/// Only an unlabeled item may use body overlap as evidence of its topic.
pub(super) fn topical_score(request: &[String], attribute: &str, text: &str) -> usize {
    let topic = if attribute.is_empty() {
        text
    } else {
        attribute
    };
    topic_score(request, &words(topic)).0
}

fn overlaps(request: &[String], topic: &[String]) -> bool {
    let size = 2.min(request.len()).min(topic.len());
    size > 0
        && request
            .windows(size)
            .any(|phrase| topic.windows(size).any(|pair| pair == phrase))
}

pub(crate) fn build_fts5_match_expression(query: &str) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    for term in query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() > 1)
    {
        if seen.insert(term.to_owned()) {
            terms.push(format!("\"{term}\"*"));
            if terms.len() >= 32 {
                break;
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// Exact scope membership, never prefix matching. Empty query lists recent items.
pub async fn search(
    pool: &SqlitePool,
    scopes: &[String],
    query: &str,
    limit: usize,
) -> Result<Vec<MemoryItem>> {
    search_items(pool, scopes, query, limit, None, SearchKind::All).await
}

pub(crate) enum SearchKind {
    Automatic,
    All,
    Instruction,
    Lesson,
}

/// The porter tokenizer may stem unrelated Vietnamese names to the same
/// token (Mây and Mai). Keep FTS's OR and prefix semantics without stemming.
pub(crate) fn lexical_match(query: &str) -> impl Fn(&MemoryItem) -> bool {
    let prefixes: Vec<_> = words(query)
        .into_iter()
        .filter(|word| word.chars().count() > 1)
        .take(32)
        .collect();
    move |item| {
        [&item.attribute, &item.content].into_iter().any(|field| {
            words(field)
                .iter()
                .any(|word| prefixes.iter().any(|term| word.starts_with(term)))
        })
    }
}

pub(crate) async fn search_items(
    pool: &SqlitePool,
    scopes: &[String],
    query: &str,
    limit: usize,
    environment: Option<RecallEnvironment<'_>>,
    kind: SearchKind,
) -> Result<Vec<MemoryItem>> {
    let include_pins = !matches!(kind, SearchKind::Automatic);
    let filter = match kind {
        SearchKind::Instruction => Some("instruction"),
        SearchKind::Lesson => Some("lesson"),
        SearchKind::Automatic | SearchKind::All => None,
    };
    let inspect_all = environment.is_none();
    let env = environment.unwrap_or_default();
    if scopes.is_empty() || limit == 0 || (!include_pins && query.trim().is_empty()) {
        return Ok(vec![]);
    }
    let keys = serde_json::to_string(scopes).map_err(|e| AppError::Validation(e.to_string()))?;
    let limit = limit.min(50) as i64;
    if query.trim().is_empty() {
        return Ok(sqlx::query_as(
            "SELECT * FROM memory_items WHERE scope IN (SELECT value FROM json_each(?1))
            AND (?3 OR ((model_id IS NULL OR model_id=?4)
              AND (tool_name IS NULL OR tool_name IN (SELECT value FROM json_each(?5)))))
            AND (?6 IS NULL OR ?6 = CASE WHEN kind='pin' OR provenance GLOB 'operator:group:*'
                 THEN 'instruction' ELSE kind END)
            ORDER BY updated_at DESC,id LIMIT ?2",
        )
        .bind(keys)
        .bind(limit)
        .bind(inspect_all)
        .bind(env.model)
        .bind(env.names())
        .bind(filter)
        .fetch_all(pool)
        .await?);
    }
    let Some(expression) = build_fts5_match_expression(query) else {
        return Ok(vec![]);
    };
    Ok(sqlx::query_as(
        "WITH hits(source_row,kind,score) AS (
            SELECT rowid,'lesson',rank FROM memory_lessons_fts WHERE memory_lessons_fts MATCH ?1
            UNION ALL SELECT rowid,'pin',rank FROM pinned_instructions_fts WHERE ?4 AND pinned_instructions_fts MATCH ?1
         )
         SELECT i.* FROM memory_items i JOIN hits USING(source_row,kind)
         WHERE i.scope IN (SELECT value FROM json_each(?2))
         AND (?7 OR ((i.model_id IS NULL OR i.model_id=?5)
              AND (i.tool_name IS NULL OR i.tool_name IN (SELECT value FROM json_each(?6)))))
         AND (?8 IS NULL OR ?8 = CASE WHEN i.kind='pin' OR i.provenance GLOB 'operator:group:*'
              THEN 'instruction' ELSE i.kind END)
         ORDER BY hits.score,i.updated_at DESC,i.id LIMIT ?3")
        .bind(expression).bind(keys).bind(limit).bind(include_pins).bind(env.model).bind(env.names()).bind(inspect_all).bind(filter).fetch_all(pool).await?)
}
/// Omitted fields keep their value. A clear is an explicit write of SQL NULL.
#[derive(Clone, Copy)]
pub(crate) enum Condition<'a> {
    Keep,
    Clear,
    Set(&'a str),
}

impl<'a> Condition<'a> {
    fn value(self) -> Option<&'a str> {
        match self {
            Self::Set(value) => Some(value),
            Self::Keep | Self::Clear => None,
        }
    }
}

pub(crate) struct Lesson<'a> {
    pub owner: &'a str,
    pub scope: &'a str,
    pub content: &'a str,
    pub attribute: Option<&'a str>,
    pub provenance: &'a str,
    pub model_id: Condition<'a>,
    pub tool_name: Condition<'a>,
    pub expires_at: Condition<'a>,
}

impl Lesson<'_> {
    /// An edit never moves a lesson or changes its author. A stale receipt cannot
    /// overwrite a later save, even if another turn writes between search and edit.
    pub async fn write(
        &self,
        pool: &SqlitePool,
        target: Option<(&str, i64)>,
        forget: bool,
    ) -> Result<MemoryItem> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(group) = self.scope.strip_prefix("conversation:group:") {
            if !group_member(&mut *tx, group, self.owner).await? {
                return Err(AppError::forbidden(
                    "memory_scope",
                    "Group membership required",
                ));
            }
        }
        // Serialize check + insert. Never coalesce across authors, scopes, conditions,
        // or instruction boundaries. Keep the original evidence on a retry.
        if target.is_none() && !forget && !self.provenance.starts_with("operator:group:") {
            let prior = sqlx::query_as::<_, MemoryItem>(
                "SELECT *, 'lesson' AS kind FROM memory_lessons
                 WHERE scope=? AND owner=? AND attribute=? AND model_id IS ? AND tool_name IS ?
                 AND expires_at IS ? AND trim(replace(content,char(13,10),char(10)))=trim(replace(?,char(13,10),char(10)))
                 AND removed_at IS NULL AND provenance NOT GLOB 'operator:group:*'
                 ORDER BY updated_at DESC,id LIMIT 1")
                .bind(self.scope).bind(self.owner).bind(self.attribute.unwrap_or_default())
                .bind(self.model_id.value()).bind(self.tool_name.value()).bind(self.expires_at.value()).bind(self.content)
                .fetch_optional(&mut *tx).await?;
            if let Some(prior) = prior {
                tx.commit().await?;
                return Ok(prior);
            }
        }
        let now = chrono::Utc::now().to_rfc3339();
        let row = if let Some((id, version)) = target {
            sqlx::query_as::<_, MemoryItem>(
                "UPDATE memory_lessons SET content=CASE WHEN ?1 OR ?2='' THEN content ELSE ?2 END,
                 attribute=CASE WHEN ?1 THEN attribute ELSE COALESCE(?3,attribute) END,
                 provenance=?4,updated_at=?5,removed_at=CASE WHEN ?1 THEN ?5 END,version=version+1,
                 model_id=CASE WHEN ?13 THEN model_id ELSE ?10 END,
                 tool_name=CASE WHEN ?14 THEN tool_name ELSE ?11 END,
                 expires_at=CASE WHEN ?15 THEN expires_at ELSE ?12 END
                 WHERE owner=?6 AND scope=?7 AND id=?8 AND version=?9 AND removed_at IS NULL
                 AND (provenance GLOB 'operator:group:*')=(?4 GLOB 'operator:group:*')
                 RETURNING *, 'lesson' AS kind",
            )
            .bind(forget)
            .bind(self.content)
            .bind(self.attribute)
            .bind(self.provenance)
            .bind(now)
            .bind(self.owner)
            .bind(self.scope)
            .bind(id)
            .bind(version)
            .bind(self.model_id.value())
            .bind(self.tool_name.value())
            .bind(self.expires_at.value())
            .bind(matches!(self.model_id, Condition::Keep))
            .bind(matches!(self.tool_name, Condition::Keep))
            .bind(matches!(self.expires_at, Condition::Keep))
            .fetch_optional(&mut *tx)
            .await?
        } else if !forget {
            sqlx::query_as::<_,MemoryItem>(
                "INSERT INTO memory_lessons(id,owner,scope,content,attribute,provenance,updated_at,model_id,tool_name,expires_at)
                 VALUES (?,?,?,?,?,?,?,?,?,?) RETURNING *, 'lesson' AS kind")
                .bind(uuid::Uuid::new_v4().to_string()).bind(self.owner).bind(self.scope)
                .bind(self.content).bind(self.attribute.unwrap_or_default()).bind(self.provenance)
                .bind(now).bind(self.model_id.value()).bind(self.tool_name.value()).bind(self.expires_at.value()).fetch_optional(&mut *tx).await?
        } else {
            None
        };
        let item = row.ok_or_else(|| {
            AppError::Conflict("Lesson unavailable or changed. Search again before editing.".into())
        })?;
        tx.commit().await?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incidental_words_do_not_authorize_automatic_recall() {
        let score = |query: &str, text: &str| topic_score(&words(query), &words(text)).0;
        let topic = "Bản tin Lục Bình";
        assert_eq!(score("Theo tiêu chí Lục Bình?", topic), 2);
        assert_eq!(score("Tôi ghi biên bản, có tin hay", topic), 0);
        assert_eq!(score("research", "Research shared"), 1);
        assert_eq!(score("", topic), 0);
        assert_eq!(score("phạm vi ngân sách", "Phạm vi góp ý lời thoại"), 0);
        assert_eq!(score("Góp ý loi thoai", "Phạm vi góp ý lời thoại"), 4);
        assert_eq!(recall_query("Đèn do"), "Đèn do dèn đo");
        assert_eq!(words("ĐA\u{306}\u{301}K LẮK"), words("dak lak"));
    }

    #[tokio::test]
    async fn automatic_recall_finds_crossed_d_through_fts() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query(
            "INSERT INTO memory_lessons(id,scope,owner,attribute,content,provenance,updated_at)
             VALUES ('note','bot:a','a','Đèn đỏ','Stop','test','now')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let hits = relevant(
            &pool,
            &["bot:a".into()],
            "den do",
            1,
            None,
            false,
            Default::default(),
        )
        .await
        .unwrap();
        assert_eq!(hits[0].id, "note");
    }

    #[test]
    fn local_ranks_complete_project_names_before_partial_matches() {
        let lesson = |name: &str| MemoryItem {
            id: name.into(),
            kind: "lesson".into(),
            attribute: name.into(),
            scope: "general".into(),
            owner: "a".into(),
            model_id: None,
            tool_name: None,
            expires_at: None,
            version: 1,
            updated_at: "now".into(),
            provenance: "test".into(),
            content: String::new(),
        };
        let raw = |text: &str| MemoryItem {
            attribute: String::new(),
            content: text.into(),
            ..lesson(text)
        };
        let hits = local(
            vec![
                raw("Riêng dự án Phố Nhỏ, chọn màu xanh"),
                raw("Đối với dự án Hải Đăng, chọn màu tím"),
                raw("Riêng dự án Hải Đăng, tránh màu đỏ"),
            ],
            "Đề xuất màu chủ đạo dự án Hải Đăng",
            3,
        );
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|hit| hit.content.contains("Hải Đăng")));
        let newsletter = local(
            vec![
                raw("Dự án Lục Bình có logo hình chiếc lá."),
                raw("Bản tin Lục Bình cần nêu rõ lợi ích."),
            ],
            "Đánh giá câu đầu bản tin Lục Bình",
            3,
        );
        assert_eq!(newsletter.len(), 1);
        assert!(newsletter[0].content.starts_with("Bản tin"));
        assert!(local(vec![raw("Phạm vi góp ý lời thoại")], "phạm vi ngân sách", 1).is_empty());
        let hits = local(
            vec![
                lesson("Dự án Hải Âu"),
                lesson("Bản tin Hải Đăng"),
                lesson("Dự án Hải Đăng"),
            ],
            "Tóm tắt du an hai dang",
            3,
        );
        assert_eq!(
            hits.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            ["Dự án Hải Đăng"]
        );
    }
}

#[cfg(test)]
mod semantic_tests {
    use super::*;
    use axum::{http::StatusCode, response::IntoResponse, routing::post, Json, Router};
    use serde_json::{json, Value};
    use std::sync::Arc;

    #[tokio::test]
    async fn full_scope_recalls_old_notes_and_overflow_preserves_keyword_hits() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let scopes = vec!["bot:a".to_owned()];
        sqlx::query("WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<128)
            INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at)
            SELECT printf('%03d',n),'bot:a','a',CASE WHEN n=128 THEN 'oranges' ELSE 'general' END,'test','now' FROM seq")
            .execute(&pool).await.unwrap();
        let batch = shortlist(&pool, &scopes, &[], false, Default::default())
            .await
            .unwrap();
        assert_eq!(batch.len(), 128);
        assert_eq!(batch.last().unwrap().content, "oranges");
        sqlx::query(
            "INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at)
            VALUES ('000','bot:a','a','unrelated','test','now')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let diverse = shortlist(&pool, &scopes, &[], false, Default::default())
            .await
            .unwrap();
        assert_eq!(diverse.len(), 128);
        assert!(diverse.iter().any(|item| item.content == "oranges"));
        let hits = search(&pool, &scopes, "oranges", 32).await.unwrap();
        let batch = shortlist(&pool, &scopes, &hits, false, Default::default())
            .await
            .unwrap();
        assert_eq!(batch.len(), 128);
        assert_eq!(batch[0].content, "oranges");
        sqlx::query("UPDATE memory_lessons SET content=printf('%0600d',1),version=version+1")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            shortlist(&pool, &scopes, &[], false, Default::default())
                .await
                .unwrap()
                .len(),
            26
        );
        assert!(shortlist(&pool, &scopes, &[], true, Default::default())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn semantic_selection_is_scoped_and_rechecks_versions() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::raw_sql("INSERT INTO memory_lessons(id,scope,owner,attribute,content,provenance,updated_at) VALUES
            ('one','bot:a','a','Lời thoại','Chỉ nhận xét cách nói','test','now'),
            ('two','bot:b','b','Private','Hidden','test','now'),
            ('three','bot:a','a','Rule','Do not share','operator:group:req','now')")
            .execute(&pool).await.unwrap();
        let scopes = vec![String::from("bot:a")];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let db = pool.clone();
        let app = Router::new().route("/", post(move |Json(request): Json<Value>| {
            let tx=tx.clone();
            let db=db.clone();
            async move {
                let state=&request["state"];
                tx.send(state.clone()).unwrap();
                match state["query"].as_str().unwrap() {
                    "edit" => {
                        sqlx::query("UPDATE memory_lessons SET content='changed', version=version+1 WHERE id='one'").execute(&db).await.unwrap();
                    }
                    "Lời thoại quota" => return StatusCode::TOO_MANY_REQUESTS.into_response(),
                    "Lời thoại timeout" => tokio::time::sleep(std::time::Duration::from_secs(3)).await,
                    "Lời thoại malformed" => return Json(json!({"answers":{}})).into_response(),
                    "implicit" | "Lời thoại exception" => {
                        let reviewing = state.get("notes").is_none();
                        if reviewing {
                            assert_eq!(request["questions"]["m0"]["instructions"]["note"],"Lời thoại. Chỉ nhận xét cách nói");
                        }
                        let score = match (state["query"].as_str(), reviewing) {
                            (Some("implicit"), true) => 0.91,
                            (Some("implicit"), false) => 0.24,
                            (_, true) => 0.11,
                            (_, false) => 0.85,
                        };
                        return Json(json!({"answers":{"m0":{"type":"noul","noul":score}}})).into_response();
                    }
                    "Lời thoại override" => return Json(json!({"answers":{"m0":{"type":"noul","noul":0.1}}})).into_response(),
                    _ => {}
                }
                Json(json!({"answers":{"m0":{"type":"noul","noul":0.85}}})).into_response()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = crate::jev::JevClient::with_endpoint("test", endpoint).unwrap();
        let prompt = "Review voice-over";
        assert!(
            relevant(&pool, &scopes, prompt, 3, None, false, Default::default())
                .await
                .unwrap()
                .is_empty()
        );
        let client =
            client.with_memory_ranking(Arc::new(rushdino_security::SecretRedactor::new(vec![
                "sensitive-marker-1234".into(),
            ])));
        let retrieve = |query| {
            relevant(
                &pool,
                &scopes,
                query,
                3,
                Some(&client),
                false,
                Default::default(),
            )
        };
        assert!(retrieve("sensitive-marker-1234").await.unwrap().is_empty());
        assert!(rx.try_recv().is_err());
        assert_eq!(retrieve(prompt).await.unwrap()[0].id, "one");
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({"query":prompt,"task":rushdino_common::prompt!(judge_memory.memory),"notes":{"m0":"Lời thoại. Chỉ nhận xét cách nói"}})
        );
        assert_eq!(retrieve("implicit").await.unwrap()[0].id, "one");
        assert!(retrieve("Lời thoại exception").await.unwrap().is_empty());
        assert!(retrieve("Lời thoại override").await.unwrap().is_empty());
        assert_eq!(retrieve("Lời thoại malformed").await.unwrap()[0].id, "one");
        assert_eq!(retrieve("Lời thoại quota").await.unwrap()[0].id, "one");
        assert_eq!(retrieve("Lời thoại timeout").await.unwrap()[0].id, "one");
        assert!(retrieve("edit").await.unwrap().is_empty());
        server.abort();
        let _ = server.await;
        assert_eq!(
            retrieve("Lời thoại offline").await.unwrap()[0].content,
            "changed"
        );
    }
}
