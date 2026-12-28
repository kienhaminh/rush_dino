//! Zero-distraction Attention Guard for proactive deliveries (`routine`, `goal`, `follow_up`).
//!
//! Pure SQLite + `NotificationPolicyConfig` with zero LLM calls. Never gates direct
//! user-initiated chat answers, `input_requests`, or `needs_you` escalations.
//!
//! Rate-limit policy: proactive deliveries exceeding `max_proactive_per_hour` for a destination
//! are suppressed (`'suppressed_rate'`) rather than queued indefinitely, preventing burst
//! catch-up storms. Quiet-hours deliveries are deferred into a single digest when
//! `batch_digest_during_quiet_hours` is enabled.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use rushdino_common::{
    config::{parse_hhmm, NotificationPolicyConfig},
    digest::sha256_null_delimited,
    AppError, Result,
};
use serde::Serialize;
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::conversation::ConversationManager;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryDecision {
    DeliverNow {
        delivery_id: String,
    },
    Deferred {
        delivery_id: String,
        deliver_after: String,
    },
    SuppressedDedup,
    SuppressedRate,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveBackgroundRun {
    pub id: String,
    pub title: String,
    pub state: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProactiveDeliverySummary {
    pub id: String,
    pub source_kind: String,
    pub bot_id: String,
    pub state: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundStatus {
    pub inbox_workers_active: usize,
    pub inbox_workers_limit: usize,
    pub follow_ups_active: usize,
    pub follow_ups_limit: usize,
    pub active_runs: Vec<ActiveBackgroundRun>,
    pub deferred_count: i64,
    pub suppressed_24h_count: i64,
    pub recent_deliveries: Vec<ProactiveDeliverySummary>,
}

/// Validates notification policy including IANA timezone parsing via `chrono_tz`.
pub fn validate_notification_policy(policy: &NotificationPolicyConfig) -> Result<()> {
    policy.validate()?;
    if let Some(tz_raw) = policy
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !tz_raw.eq_ignore_ascii_case("UTC") && !tz_raw.eq_ignore_ascii_case("local") {
            tz_raw.parse::<Tz>().map_err(|_| {
                AppError::Validation(format!(
                    "notifications.timezone `{tz_raw}` is not a valid IANA timezone"
                ))
            })?;
        }
    }
    Ok(())
}

fn naive_end_utc<TzImpl: TimeZone>(
    tz: &TzImpl,
    local_now: DateTime<TzImpl>,
    start: NaiveTime,
    end: NaiveTime,
) -> Option<DateTime<Utc>> {
    let time = local_now.time();
    let in_quiet = if start < end {
        time >= start && time < end
    } else {
        // Overnight range, e.g. 22:00..08:00.
        time >= start || time < end
    };
    if !in_quiet {
        return None;
    }
    let end_date = if start < end || time < end {
        local_now.date_naive()
    } else {
        local_now.date_naive().succ_opt()?
    };
    let naive_end = end_date.and_time(end);
    let end_local = match tz.from_local_datetime(&naive_end) {
        chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) => dt,
        chrono::LocalResult::None => {
            // Spring-forward gap: the scheduled wall time does not exist on this day.
            tz.from_local_datetime(&(naive_end + Duration::hours(1)))
                .earliest()?
        }
    };
    Some(end_local.with_timezone(&Utc))
}

/// Returns the UTC end of the active quiet-hours window, or `None` if outside quiet hours.
pub fn quiet_hours_end_utc(
    policy: &NotificationPolicyConfig,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let (start_raw, end_raw) = (
        policy
            .quiet_hours_start
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?,
        policy
            .quiet_hours_end
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?,
    );
    let (sh, sm) = parse_hhmm(start_raw)?;
    let (eh, em) = parse_hhmm(end_raw)?;
    let start = NaiveTime::from_hms_opt(sh, sm, 0)?;
    let end = NaiveTime::from_hms_opt(eh, em, 0)?;
    if start == end {
        return None;
    }
    let tz_raw = policy
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match tz_raw {
        Some(raw) if raw.eq_ignore_ascii_case("local") => {
            naive_end_utc(&Local, now.with_timezone(&Local), start, end)
        }
        Some(raw) if !raw.eq_ignore_ascii_case("UTC") => {
            let tz: Tz = raw.parse().ok()?;
            naive_end_utc(&tz, now.with_timezone(&tz), start, end)
        }
        _ => naive_end_utc(&Utc, now, start, end),
    }
}

/// Evaluates a proactive delivery inside the caller's `BEGIN IMMEDIATE` transaction and records
/// its outcome in `proactive_deliveries`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn evaluate_proactive_in(
    tx: &mut SqliteConnection,
    policy: &NotificationPolicyConfig,
    destination: &str,
    source_kind: &str,
    source_id: &str,
    bot_id: &str,
    body: &str,
    now: DateTime<Utc>,
) -> Result<DeliveryDecision> {
    let normalized = body.trim();
    let content_hash = sha256_null_delimited(&[destination, source_id, normalized]);
    let now_str = now.to_rfc3339();
    let id = Uuid::new_v4().to_string();

    // 1. Deduplicate identical proactive messages within `dedup_window_secs`.
    let dedup_cutoff = (now - Duration::seconds(policy.dedup_window_secs as i64)).to_rfc3339();
    let duplicate: bool = sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM proactive_deliveries \
             WHERE destination = ?1 AND source_id = ?2 AND content_hash = ?3 \
               AND state IN ('delivered', 'deferred') \
               AND julianday(created_at) >= julianday(?4) \
         )",
    )
    .bind(destination)
    .bind(source_id)
    .bind(&content_hash)
    .bind(&dedup_cutoff)
    .fetch_one(&mut *tx)
    .await?;
    if duplicate {
        sqlx::query(
            "INSERT INTO proactive_deliveries \
             (id, destination, source_kind, source_id, bot_id, content_hash, body, state, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'suppressed_dedup', ?8)",
        )
        .bind(&id)
        .bind(destination)
        .bind(source_kind)
        .bind(source_id)
        .bind(bot_id)
        .bind(&content_hash)
        .bind(normalized)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        return Ok(DeliveryDecision::SuppressedDedup);
    }

    // 2. Quiet hours: defer to end-of-window digest or suppress.
    if let Some(end_utc) = quiet_hours_end_utc(policy, now) {
        if policy.batch_digest_during_quiet_hours {
            let deliver_after = end_utc.to_rfc3339();
            sqlx::query(
                "INSERT INTO proactive_deliveries \
                 (id, destination, source_kind, source_id, bot_id, content_hash, body, state, deliver_after, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'deferred', ?8, ?9)",
            )
            .bind(&id)
            .bind(destination)
            .bind(source_kind)
            .bind(source_id)
            .bind(bot_id)
            .bind(&content_hash)
            .bind(normalized)
            .bind(&deliver_after)
            .bind(&now_str)
            .execute(&mut *tx)
            .await?;
            return Ok(DeliveryDecision::Deferred {
                delivery_id: id,
                deliver_after,
            });
        }
        sqlx::query(
            "INSERT INTO proactive_deliveries \
             (id, destination, source_kind, source_id, bot_id, content_hash, body, state, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'suppressed_rate', ?8)",
        )
        .bind(&id)
        .bind(destination)
        .bind(source_kind)
        .bind(source_id)
        .bind(bot_id)
        .bind(&content_hash)
        .bind(normalized)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        return Ok(DeliveryDecision::SuppressedRate);
    }

    // 3. Per-destination rolling hourly rate cap.
    // A flushed quiet-hours digest delivers N deferred rows as one message sharing `delivered_at`,
    // so count each flushed digest batch as 1 delivery toward the hourly cap.
    let hour_cutoff = (now - Duration::hours(1)).to_rfc3339();
    let delivered_last_hour: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT CASE WHEN deliver_after IS NOT NULL THEN delivered_at ELSE id END) \
         FROM proactive_deliveries \
         WHERE destination = ?1 AND state = 'delivered' \
           AND delivered_at IS NOT NULL \
           AND julianday(delivered_at) >= julianday(?2)",
    )
    .bind(destination)
    .bind(&hour_cutoff)
    .fetch_one(&mut *tx)
    .await?;
    if delivered_last_hour >= i64::from(policy.max_proactive_per_hour) {
        sqlx::query(
            "INSERT INTO proactive_deliveries \
             (id, destination, source_kind, source_id, bot_id, content_hash, body, state, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'suppressed_rate', ?8)",
        )
        .bind(&id)
        .bind(destination)
        .bind(source_kind)
        .bind(source_id)
        .bind(bot_id)
        .bind(&content_hash)
        .bind(normalized)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        return Ok(DeliveryDecision::SuppressedRate);
    }

    // 4. Allow immediate delivery.
    sqlx::query(
        "INSERT INTO proactive_deliveries \
         (id, destination, source_kind, source_id, bot_id, content_hash, body, state, created_at, delivered_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'delivered', ?8, ?8)",
    )
    .bind(&id)
    .bind(destination)
    .bind(source_kind)
    .bind(source_id)
    .bind(bot_id)
    .bind(&content_hash)
    .bind(normalized)
    .bind(&now_str)
    .execute(&mut *tx)
    .await?;
    Ok(DeliveryDecision::DeliverNow { delivery_id: id })
}

struct DeferredRow {
    id: String,
    bot_id: String,
    body: String,
}

/// Flushes due deferred proactive deliveries into one digest message per eligible destination.
/// Drops stale deferred rows whose destination is archived or inactive.
pub async fn flush_due_deferred(
    pool: &SqlitePool,
    conversations: &ConversationManager,
    now: DateTime<Utc>,
    force_all: bool,
) -> Result<usize> {
    let now_str = now.to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows = if force_all {
        sqlx::query(
            "SELECT id, destination, bot_id, body FROM proactive_deliveries \
             WHERE state = 'deferred' ORDER BY created_at ASC, id ASC",
        )
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "SELECT id, destination, bot_id, body FROM proactive_deliveries \
             WHERE state = 'deferred' AND deliver_after IS NOT NULL \
               AND julianday(deliver_after) <= julianday(?1) \
             ORDER BY created_at ASC, id ASC",
        )
        .bind(&now_str)
        .fetch_all(&mut *tx)
        .await?
    };
    if rows.is_empty() {
        return Ok(0);
    }

    let mut by_key: BTreeMap<(String, String), Vec<DeferredRow>> = BTreeMap::new();
    for row in rows {
        let dest: String = row.get("destination");
        let bot_id: String = row.get("bot_id");
        // Keep channel digests strictly per (channel, bot) so multi-bot seats never mix senders.
        let group_bot = if crate::channel_turn::channel_of_conversation(&dest).is_some() {
            bot_id.clone()
        } else {
            String::new()
        };
        by_key
            .entry((dest, group_bot))
            .or_default()
            .push(DeferredRow {
                id: row.get("id"),
                bot_id,
                body: row.get("body"),
            });
    }

    let mut flushed = 0usize;
    let mut notify_destinations = Vec::new();
    for ((dest, group_bot), items) in by_key {
        let bot_check = (!group_bot.is_empty()).then_some(group_bot.as_str());
        let Some(target) = super::destination_target_in(&mut tx, &dest, bot_check).await? else {
            for item in &items {
                sqlx::query("DELETE FROM proactive_deliveries WHERE id = ?1")
                    .bind(&item.id)
                    .execute(&mut *tx)
                    .await?;
            }
            continue;
        };

        let digest = if items.len() == 1 {
            items[0].body.clone()
        } else {
            let bullets = items
                .iter()
                .map(|i| format!("- {}", i.body.trim()))
                .collect::<Vec<_>>()
                .join("\n");
            format!("Quiet-hours digest ({} updates):\n\n{bullets}", items.len())
        };
        let digest_id = format!("digest:{}", Uuid::new_v4());
        let sender_bot = if !group_bot.is_empty() {
            group_bot.as_str()
        } else {
            items[0].bot_id.as_str()
        };
        super::deliver_proactive_in(
            &mut tx,
            conversations,
            &target,
            &dest,
            sender_bot,
            &digest_id,
            &digest,
            None,
            now,
            true,
        )
        .await?;
        if matches!(target, super::DestinationTarget::UserChat) {
            rushdino_common::user_notifications::record_outcome(&mut tx, &digest_id).await?;
        }

        for item in &items {
            sqlx::query(
                "UPDATE proactive_deliveries \
                 SET state = 'delivered', delivered_at = ?2 \
                 WHERE id = ?1",
            )
            .bind(&item.id)
            .bind(&now_str)
            .execute(&mut *tx)
            .await?;
            flushed += 1;
        }
        notify_destinations.push(dest);
    }

    tx.commit().await?;
    for dest in notify_destinations {
        conversations.notify_commit(&dest);
    }
    Ok(flushed)
}

/// Reads live worker concurrency, active background runs, and proactive delivery counters.
pub async fn background_status(
    pool: &SqlitePool,
    safety: &super::Safety,
) -> Result<BackgroundStatus> {
    let (inbox_workers_active, inbox_workers_limit) = safety.inbox_gate.snapshot();
    let (follow_ups_active, follow_ups_limit) = safety.follow_up_gate.snapshot();

    let run_rows = sqlx::query(
        "SELECT id, title, state, COALESCE(source, '') AS source, parent_session_id, started_at, updated_at \
         FROM runtime_runs \
         WHERE state NOT IN ('completed', 'failed', 'aborted') \
           AND (source IN ('routine', 'recovery') OR source LIKE 'agent:%') \
         ORDER BY updated_at DESC LIMIT 25",
    )
    .fetch_all(pool)
    .await?;
    let active_runs = run_rows
        .into_iter()
        .map(|r| ActiveBackgroundRun {
            id: r.get("id"),
            title: r.get("title"),
            state: r.get("state"),
            source: r.get("source"),
            parent_session_id: r.get("parent_session_id"),
            started_at: r.get("started_at"),
            updated_at: r.get("updated_at"),
        })
        .collect();

    let deferred_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM proactive_deliveries WHERE state = 'deferred'")
            .fetch_one(pool)
            .await?;
    let since_24h = (Utc::now() - Duration::hours(24)).to_rfc3339();
    let suppressed_24h_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM proactive_deliveries \
         WHERE state IN ('suppressed_dedup', 'suppressed_rate') \
           AND julianday(created_at) >= julianday(?1)",
    )
    .bind(&since_24h)
    .fetch_one(pool)
    .await?;
    // `recent_deliveries` is retained empty for `[level 3]` wire compatibility without querying
    // every 5s poll (the Desktop UI does not render it).
    let recent_deliveries = Vec::new();

    Ok(BackgroundStatus {
        inbox_workers_active,
        inbox_workers_limit,
        follow_ups_active,
        follow_ups_limit,
        active_runs,
        deferred_count,
        suppressed_24h_count,
        recent_deliveries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn validates_quiet_hours_and_timezone() {
        let mut p = NotificationPolicyConfig {
            quiet_hours_start: Some("22:00".into()),
            quiet_hours_end: Some("08:00".into()),
            timezone: Some("America/New_York".into()),
            ..Default::default()
        };
        assert!(validate_notification_policy(&p).is_ok());

        p.timezone = Some("Mars/Olympus".into());
        assert!(validate_notification_policy(&p).is_err());

        p.timezone = Some("America/NewYork".into());
        assert!(validate_notification_policy(&p).is_err());

        p.timezone = Some("UTC".into());
        p.quiet_hours_end = None;
        assert!(validate_notification_policy(&p).is_err());

        p.quiet_hours_end = Some("22:00".into());
        assert!(validate_notification_policy(&p).is_err());
    }

    #[test]
    fn quiet_hours_handles_overnight_windows() {
        let p = NotificationPolicyConfig {
            quiet_hours_start: Some("22:00".into()),
            quiet_hours_end: Some("08:00".into()),
            timezone: Some("UTC".into()),
            ..Default::default()
        };
        let late = DateTime::parse_from_rfc3339("2026-12-21T23:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = quiet_hours_end_utc(&p, late).unwrap();
        assert_eq!(end.to_rfc3339(), "2026-12-22T08:00:00+00:00");

        let early = DateTime::parse_from_rfc3339("2026-12-22T05:15:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            quiet_hours_end_utc(&p, early).unwrap().to_rfc3339(),
            "2026-12-22T08:00:00+00:00"
        );

        let noon = DateTime::parse_from_rfc3339("2026-12-22T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(quiet_hours_end_utc(&p, noon).is_none());

        // DST spring-forward gap in America/New_York on 2026-03-08 (02:00 -> 03:00 EDT).
        // `02:30` does not exist on that date; must shift forward to 03:30 EDT (07:30 UTC)
        // instead of failing open and delivering immediately during quiet hours.
        let dst_policy = NotificationPolicyConfig {
            quiet_hours_start: Some("01:00".into()),
            quiet_hours_end: Some("02:30".into()),
            timezone: Some("America/New_York".into()),
            ..Default::default()
        };
        let during_gap = DateTime::parse_from_rfc3339("2026-03-08T06:30:00Z") // 01:30 EST
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            quiet_hours_end_utc(&dst_policy, during_gap)
                .unwrap()
                .to_rfc3339(),
            "2026-03-08T07:30:00+00:00"
        );
    }

    #[tokio::test]
    async fn heartbeat_notifications_share_delivery_and_dedup_policy() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let policy = NotificationPolicyConfig {
            dedup_window_secs: 3600,
            ..Default::default()
        };
        let now = Utc::now();
        let mut tx = pool.begin().await.unwrap();
        for attempt in 0..2 {
            let decision = evaluate_proactive_in(
                &mut tx,
                &policy,
                "desktop",
                "heartbeat",
                "bot",
                "bot",
                "Build failed",
                now,
            )
            .await
            .unwrap();
            if attempt == 0 {
                assert!(matches!(decision, DeliveryDecision::DeliverNow { .. }));
            } else {
                assert!(matches!(decision, DeliveryDecision::SuppressedDedup));
            }
        }
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn dedup_rate_cap_quiet_hours_flush_and_archived_cleanup() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let convs = ConversationManager::new(Arc::new(pool.clone()));
        let now = DateTime::parse_from_rfc3339("2026-12-21T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        sqlx::query(
            "INSERT INTO conversations(id, title, source, created_at, updated_at) \
             VALUES ('c-live', 'Live', 'desktop', ?1, ?1), ('c-arch', 'Old', 'desktop', ?1, ?1)",
        )
        .bind(now.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE conversations SET archived_at = ?1 WHERE id = 'c-arch'")
            .bind(now.to_rfc3339())
            .execute(&pool)
            .await
            .unwrap();

        let policy = NotificationPolicyConfig {
            max_proactive_per_hour: 2,
            dedup_window_secs: 3600,
            ..Default::default()
        };

        // Deliver #1, dedup repeat, deliver #2, rate-cap #3.
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let d1 = evaluate_proactive_in(
            &mut tx,
            &policy,
            "c-live",
            "routine",
            "r1",
            "main",
            "Build red",
            now,
        )
        .await
        .unwrap();
        assert!(matches!(d1, DeliveryDecision::DeliverNow { .. }));

        let dup = evaluate_proactive_in(
            &mut tx,
            &policy,
            "c-live",
            "routine",
            "r1",
            "main",
            "Build red",
            now,
        )
        .await
        .unwrap();
        assert_eq!(dup, DeliveryDecision::SuppressedDedup);

        let d2 = evaluate_proactive_in(
            &mut tx,
            &policy,
            "c-live",
            "routine",
            "r1",
            "main",
            "Build green",
            now,
        )
        .await
        .unwrap();
        assert!(matches!(d2, DeliveryDecision::DeliverNow { .. }));

        let capped = evaluate_proactive_in(
            &mut tx, &policy, "c-live", "routine", "r2", "main", "Disk 85%", now,
        )
        .await
        .unwrap();
        assert_eq!(capped, DeliveryDecision::SuppressedRate);
        tx.commit().await.unwrap();

        // Quiet-hours deferral on both live and archived destinations.
        let q_policy = NotificationPolicyConfig {
            quiet_hours_start: Some("22:00".into()),
            quiet_hours_end: Some("08:00".into()),
            timezone: Some("UTC".into()),
            batch_digest_during_quiet_hours: true,
            ..Default::default()
        };
        let night = DateTime::parse_from_rfc3339("2026-12-21T23:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(matches!(
            evaluate_proactive_in(
                &mut tx,
                &q_policy,
                "c-live",
                "goal",
                "g1",
                "main",
                "Goal 1 done",
                night
            )
            .await
            .unwrap(),
            DeliveryDecision::Deferred { .. }
        ));
        assert!(matches!(
            evaluate_proactive_in(
                &mut tx,
                &q_policy,
                "c-live",
                "goal",
                "g2",
                "main",
                "Goal 2 done",
                night
            )
            .await
            .unwrap(),
            DeliveryDecision::Deferred { .. }
        ));
        assert!(matches!(
            evaluate_proactive_in(
                &mut tx,
                &q_policy,
                "c-arch",
                "follow_up",
                "f1",
                "main",
                "Stale",
                night
            )
            .await
            .unwrap(),
            DeliveryDecision::Deferred { .. }
        ));
        tx.commit().await.unwrap();

        // Before quiet hours end: nothing flushed.
        assert_eq!(
            flush_due_deferred(&pool, &convs, night + Duration::hours(2), false)
                .await
                .unwrap(),
            0
        );

        // At end of quiet hours: live digest delivered (2 items batched into 1 msg), archived dropped.
        let morning = DateTime::parse_from_rfc3339("2026-12-22T08:01:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            flush_due_deferred(&pool, &convs, morning, false)
                .await
                .unwrap(),
            2
        );
        let remaining_deferred: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM proactive_deliveries WHERE state = 'deferred'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(remaining_deferred, 0);
        let msg_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = 'c-live'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(msg_count, 1);

        // The 2-item flushed digest must count as only 1 delivery toward `max_proactive_per_hour = 2`,
        // so one immediate proactive delivery right after flush is still allowed.
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let after_digest = evaluate_proactive_in(
            &mut tx,
            &policy,
            "c-live",
            "routine",
            "r-morning",
            "main",
            "Morning update",
            morning + Duration::minutes(1),
        )
        .await
        .unwrap();
        assert!(matches!(after_digest, DeliveryDecision::DeliverNow { .. }));
        tx.commit().await.unwrap();

        // Deferred rows for disabled desktop_peer bots are dropped cleanly on flush.
        let peer_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO bots(id, slug, display_name, description, system_prompt, inbox_enabled, is_main, created_at) \
             VALUES (?1, 'disabled-peer', 'Disabled', 'd', 'sys', 0, 0, ?2)",
        )
        .bind(&peer_id)
        .bind(morning.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        let peer_conv = format!("desktop-peer:{peer_id}");
        sqlx::query(
            "INSERT INTO conversations(id, title, source, created_at, updated_at) \
             VALUES (?1, 'Peer', 'desktop_peer', ?2, ?2)",
        )
        .bind(&peer_conv)
        .bind(morning.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(matches!(
            evaluate_proactive_in(
                &mut tx,
                &q_policy,
                &peer_conv,
                "follow_up",
                "f-peer",
                &peer_id,
                "Hi",
                night
            )
            .await
            .unwrap(),
            DeliveryDecision::Deferred { .. }
        ));
        tx.commit().await.unwrap();
        assert_eq!(
            flush_due_deferred(&pool, &convs, morning, false)
                .await
                .unwrap(),
            0
        );
        let peer_deferred: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM proactive_deliveries WHERE destination = ?1")
                .bind(&peer_conv)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(peer_deferred, 0);
    }

    #[tokio::test]
    async fn unified_delivery_desktop_peer_telegram_dm_and_multibot_channel_flush() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let convs = ConversationManager::new(Arc::new(pool.clone()));
        let night = DateTime::parse_from_rfc3339("2026-12-21T23:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let morning = DateTime::parse_from_rfc3339("2026-12-22T08:01:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let q_policy = NotificationPolicyConfig {
            quiet_hours_start: Some("22:00".into()),
            quiet_hours_end: Some("08:00".into()),
            timezone: Some("UTC".into()),
            batch_digest_during_quiet_hours: true,
            ..Default::default()
        };

        // 1. desktop-peer:<peer> with enabled inbox_enabled bot.
        let peer_id = Uuid::new_v4().to_string();
        let peer_conv = format!("desktop-peer:{peer_id}");
        sqlx::query(
            "INSERT INTO bots(id, slug, display_name, description, system_prompt, inbox_enabled, is_main, created_at) \
             VALUES (?1, 'peer-alpha', 'Alpha', 'd', 'sys', 1, 0, ?2)",
        )
        .bind(&peer_id)
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO conversations(id, title, kind, owner_id, source, created_at, updated_at) \
             VALUES (?1, 'Alpha', 'user', 'local', 'desktop_peer', ?2, ?2)",
        )
        .bind(&peer_conv)
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();

        // 2. telegram-dm:<bot>:<account>:<chat_id> with active pairing.
        let tg_conv = format!("telegram-dm:{peer_id}:123456:987654");
        sqlx::query(
            "INSERT INTO bot_telegram_connections(agent_id, enabled, bot_username, allowed_chat_id, state, created_at, updated_at) \
             VALUES (?1, 1, 'alpha_bot', 987654, 'connected', ?2, ?2)",
        )
        .bind(&peer_id)
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO conversations(id, title, kind, owner_id, source, created_at, updated_at) \
             VALUES (?1, 'TG', 'user', 'local', 'telegram_dm', ?2, ?2)",
        )
        .bind(&tg_conv)
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();

        // 3. Multi-bot channel-<id> with two seated bots (and one unseated bot).
        let bot_b = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO bots(id, slug, display_name, description, system_prompt, inbox_enabled, is_main, created_at) \
             VALUES (?1, 'peer-beta', 'Beta', 'd', 'sys', 1, 0, ?2)",
        )
        .bind(&bot_b)
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO channels(id, platform, external_chat_id, kind, title, state, conversation_id, created_at, updated_at) \
             VALUES ('chan-1', 'telegram', 'ext-1', 'group', 'Team', 'active', 'channel-chan-1', ?1, ?1)",
        )
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO channel_seats(channel_id, bot_id, role, created_at) \
             VALUES ('chan-1', ?1, 'lead', ?3), ('chan-1', ?2, 'member', ?3)",
        )
        .bind(&peer_id)
        .bind(&bot_b)
        .bind(night.to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();

        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        for (dest, bot, src_id, text) in [
            (&peer_conv, peer_id.as_str(), "s1", "Peer update"),
            (&tg_conv, peer_id.as_str(), "s2", "TG update"),
            (
                &"channel-chan-1".to_owned(),
                peer_id.as_str(),
                "s3",
                "From alpha",
            ),
            (
                &"channel-chan-1".to_owned(),
                bot_b.as_str(),
                "s4",
                "From beta",
            ),
            (
                &"channel-chan-1".to_owned(),
                "unseated-bot",
                "s5",
                "Should drop",
            ),
        ] {
            let dec = evaluate_proactive_in(
                &mut tx, &q_policy, dest, "routine", src_id, bot, text, night,
            )
            .await
            .unwrap();
            assert!(matches!(dec, DeliveryDecision::Deferred { .. }));
        }
        tx.commit().await.unwrap();

        let flushed = flush_due_deferred(&pool, &convs, morning, false)
            .await
            .unwrap();
        assert_eq!(flushed, 4);

        // desktop-peer must land in agent_messages as deliverable from peer -> operator.
        let (from, to, kind): (String, String, String) = sqlx::query_as(
            "SELECT from_agent, to_agent, kind FROM bot_messages WHERE content LIKE '%Peer update%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(from, peer_id);
        assert_eq!(to, "operator");
        assert_eq!(kind, "deliverable");
        let peer_msgs: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = ?1")
                .bind(&peer_conv)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(peer_msgs, 0);

        // telegram_dm must insert into messages.
        let tg_msgs: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = ?1")
                .bind(&tg_conv)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(tg_msgs, 1);

        // channel-chan-1 must keep each bot's digest attributed separately and drop unseated bots.
        let chan_rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT bot_id, text FROM channel_messages WHERE channel_id = 'chan-1' AND direction = 'out'",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(chan_rows.len(), 2);
        let alpha_msg = chan_rows
            .iter()
            .find(|(b, _)| b == &peer_id)
            .expect("alpha channel digest");
        assert!(alpha_msg.1.contains("From alpha"));
        assert!(!alpha_msg.1.contains("From beta"));
        let beta_msg = chan_rows
            .iter()
            .find(|(b, _)| b == &bot_b)
            .expect("beta channel digest");
        assert!(beta_msg.1.contains("From beta"));
    }
}
