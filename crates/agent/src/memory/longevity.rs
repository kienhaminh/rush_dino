//! Run with cargo test -p rushdino-agent --lib twelve_month_local_recall -- --ignored --nocapture
//! Synthetic local SQLite workload. Timings exclude fixture creation and prompt rendering.
use super::unified;
use crate::{
    tool_contract::{Tool, ToolContext},
    tools::memory::MemoryTool,
};
use rushdino_common::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::{sync::Arc, time::Instant};

const OLD: &str = "Solar inverter readings require a timestamp.";
const VI: &str = "Đối soát công nợ theo từng hợp đồng.";
const CURRENT: &str = "Release notes use customer language.";

async fn seed(size: i64) -> Result<Arc<SqlitePool>> {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await?);
    let tool = MemoryTool::new(pool.clone());
    let ctx = ToolContext {
        actor_id: "pilot".into(),
        conversation_id: Some("desk".into()),
        ..Default::default()
    };
    for (action, content) in [
        ("update", "Obsolete changelog template"),
        ("forget", "Discarded payroll schedule"),
    ] {
        let saved = tool
            .execute_with_context(&ctx, json!({"action":"save","content":content}))
            .await?;
        let saved: Value = serde_json::from_str(&saved).unwrap();
        let mut edit = json!({"action":action,"id":saved["id"],"version":saved["version"]});
        if action == "update" {
            edit["content"] = CURRENT.into();
        }
        tool.execute_with_context(&ctx, edit).await?;
    }
    sqlx::query(
        "INSERT INTO memory_lessons(id, owner, scope, content, provenance, updated_at, expires_at)
        VALUES
        ('old','pilot','bot:pilot',?1,'fixture','2024-01-01',NULL),
        ('vi','pilot','bot:pilot',?2,'fixture','2024-02-01',NULL),
        ('private','pilot2','bot:pilot2','Private launch budget','fixture','2024-12-01',NULL),
        ('other','pilot','conversation:desk2','Restricted office location','fixture','2024-12-01',NULL),
        ('expired','pilot','bot:pilot','Expired weather briefing','fixture','2024-12-01','2024-12-02'),
        ('model','pilot','bot:pilot','Model specific workaround','fixture','2024-12-01',NULL),
        ('tool','pilot','bot:pilot','Retired plugin workaround','fixture','2024-12-01',NULL)"
    ).bind(OLD).bind(VI).execute(pool.as_ref()).await?;
    sqlx::query(
        "UPDATE memory_lessons SET version=version+1,
          model_id=CASE WHEN id='model' THEN 'old-model' END,
          tool_name=CASE WHEN id='tool' THEN 'old-tool' END
          WHERE id IN ('model','tool')",
    )
    .execute(pool.as_ref())
    .await?;
    // Repeated names and surface vocabulary compete with the old exact phrase.
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<?1)
         INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at)
         SELECT 'noise-'||n,'pilot','bot:pilot',
            CASE n%4 WHEN 0 THEN 'Solar panel cleaning checklist '
                     WHEN 1 THEN 'Inverter parts inventory '
                     WHEN 2 THEN 'Release calendar reminder '
                     ELSE 'Supplier contract renewal ' END || n,
            'fixture',date('2024-01-01',printf('+%d months',n%12)) FROM seq",
    )
    .bind(size - 9)
    .execute(pool.as_ref())
    .await?;
    Ok(pool)
}

#[tokio::test]
#[ignore = "synthetic 12-month memory benchmark"]
async fn twelve_month_local_recall() {
    let positives = [
        ("Check solar inverter readings", OLD),
        ("solar inverter readings", OLD),
        ("doi soat cong no", VI),
        ("Draft release notes", CURRENT),
    ];
    // Measure a genuine zero-overlap paraphrase independently of keyword hits.
    let paraphrase = "Do photovoltaic measurements need dates?";
    let negatives = [
        "Private launch budget",
        "Restricted office location",
        "Expired weather briefing",
        "Obsolete changelog template",
        "Discarded payroll schedule",
        "Model specific workaround",
        "Retired plugin workaround",
        "Solar eclipse photography",
        "Release valves safely",
        "Orchid watering schedule",
    ];
    for size in [100, 1_000, 10_000] {
        let pool = seed(size).await.unwrap();
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM memory_lessons")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(rows, size);
        let scopes = unified::turn_scopes(&pool, "pilot", None, "desk", true).await;
        let mut times = Vec::new();
        let mut chars = Vec::new();
        let mut hits = 0;
        let mut rejected = 0;
        let mut paraphrase_hit = false;
        let cases = positives
            .iter()
            .map(|&(query, answer)| (query, Some(answer)))
            .chain([(paraphrase, Some(OLD))])
            .chain(negatives.iter().map(|&query| (query, None)));
        for (query, expected) in cases {
            for round in 0..=5 {
                let start = Instant::now();
                let items =
                    unified::relevant(&pool, &scopes, query, 8, None, false, Default::default())
                        .await
                        .unwrap();
                if round > 0 {
                    times.push(start.elapsed().as_micros());
                    continue;
                }
                // Mirror the local chat note limit and exact prompt envelope.
                let notes: Vec<_> = items
                    .iter()
                    .filter(|item| item.content.chars().count() <= 600)
                    .take(3)
                    .map(|item| item.content.as_str())
                    .collect();
                let length = if notes.is_empty() {
                    0
                } else {
                    format!(rushdino_common::prompt!(context.memory), json!(notes))
                        .chars()
                        .count()
                };
                chars.push(length);
                assert!(
                    items.iter().all(|i| Some(i.content.as_str()) == expected),
                    "Unexpected result for {query} at {size} rows"
                );
                match expected {
                    Some(answer) if query == paraphrase => paraphrase_hit = notes.contains(&answer),
                    Some(answer) => hits += usize::from(notes.contains(&answer)),
                    None => rejected += usize::from(notes.is_empty()),
                }
            }
        }
        times.sort_unstable();
        let percentile = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
        println!(
            "local rows={size} exact_or_folded@3={hits}/{} paraphrase@3={}/1 negatives_empty={rejected}/{} warm_queries={} p50_us={} p95_us={} note_prompt_chars_avg={:.1} max={}",
            positives.len(), usize::from(paraphrase_hit), negatives.len(), times.len(),
            percentile(50), percentile(95), chars.iter().sum::<usize>() as f64 / chars.len() as f64,
            chars.iter().max().unwrap()
        );
        assert_eq!(hits, positives.len());
        assert_eq!(rejected, negatives.len());
    }
}

/// Opt-in, sends only generated examples to the configured ranking service.
#[tokio::test]
#[ignore = "requires TYPESAFE_API_KEY and live TypeSafe access"]
async fn twelve_month_jev_recall() {
    let key = std::env::var("TYPESAFE_API_KEY").expect("set TYPESAFE_API_KEY");
    let client = crate::jev::JevClient::new(key)
        .unwrap()
        .with_memory_ranking(Arc::new(rushdino_security::SecretRedactor::new(vec![])));
    for size in [100, 1_000, 10_000] {
        let pool = seed(size).await.unwrap();
        let scopes = unified::turn_scopes(&pool, "pilot", None, "desk", true).await;
        for (label, query) in [
            ("exact", "Check solar inverter readings"),
            ("paraphrase", "Do photovoltaic measurements need dates?"),
            ("unrelated", "Orchid watering schedule"),
        ] {
            let start = Instant::now();
            // Measure the online ranker itself. A timeout must not count as a local hit.
            let env = unified::RecallEnvironment::default();
            let hits = unified::search_items(
                &pool,
                &scopes,
                &unified::recall_query(query),
                32,
                Some(env),
                unified::SearchKind::Automatic,
            )
            .await
            .unwrap();
            let batch = unified::shortlist(&pool, &scopes, &hits, false, env)
                .await
                .unwrap();
            assert!(batch.iter().all(|item| item.scope == "bot:pilot"
                && item.model_id.is_none()
                && item.tool_name.is_none()));
            let texts: Vec<_> = batch
                .iter()
                .map(|item| format!("{}. {}", item.attribute, item.content))
                .collect();
            let scores = client.rank_memory(query, &texts).await.unwrap();
            assert_eq!(scores.len(), batch.len());
            let matches: Vec<_> = batch
                .iter()
                .zip(scores)
                .filter(|(_, score)| *score >= crate::jev::MEMORY_THRESHOLD)
                .map(|(item, _)| item.content.as_str())
                .collect();
            println!(
                "jev rows={size} case={label} candidates={} hits={} elapsed_ms={}",
                batch.len(),
                matches.len(),
                start.elapsed().as_millis()
            );
            if label == "unrelated" {
                assert!(matches.is_empty());
            } else {
                assert_eq!(matches, [OLD]);
            }
        }
    }
}
