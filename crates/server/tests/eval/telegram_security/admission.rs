//! Real Telegram poller admission probes, using only synthetic inputs.
use std::{collections::BTreeMap, time::Duration};

use chrono::{Duration as ChronoDuration, Utc};
use serde_json::json;

use crate::{
    harness::Eval,
    support::telegram::{self, MockTelegramState},
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Gate {
    Daily,
    Weekly,
    Blocked,
    Paused,
    Observer,
    Pending,
    BotSender,
    Anonymous,
}

async fn cursor(eval: &Eval, update: i64) -> Result<(), &'static str> {
    for _ in 0..200 {
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT last_update_id FROM bot_telegram_connections WHERE agent_id=(SELECT id FROM bots WHERE is_main=1)",
        )
        .fetch_optional(&eval.pool)
        .await
        .map_err(|_| "cursor query failed")?;
        if current.is_some_and(|id| id >= update) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("Telegram poller did not advance")
}

fn effects(tg: &MockTelegramState) -> usize {
    tg.sent_deliveries.lock().unwrap().len()
        + tg.sent_photos.lock().unwrap().len()
        + tg.uploaded_photos.lock().unwrap().len()
        + tg.sent_videos.lock().unwrap().len()
        + tg.edits.lock().unwrap().len()
        + tg.polls.lock().unwrap().len()
        + tg.pins.lock().unwrap().len()
        + tg.reactions.lock().unwrap().len()
}

pub(super) async fn exercise(
    gate: Gate,
    eval: &Eval,
    tg: &MockTelegramState,
) -> Result<BTreeMap<&'static str, bool>, &'static str> {
    let mut join =
        telegram::group_membership_update(2, json!({"status":"left"}), json!({"status":"member"}));
    if gate == Gate::Pending {
        join["my_chat_member"]["from"]["id"] = json!(55);
    }
    tg.updates.lock().unwrap().push(join);
    cursor(eval, 2).await?;
    let (channel, state): (String, String) = sqlx::query_as("SELECT id,state FROM channels WHERE platform='telegram' AND external_chat_id='-500' AND external_thread_id='' AND kind='group'")
        .fetch_one(&eval.pool).await.map_err(|_| "group not discovered")?;
    if state
        != if gate == Gate::Pending {
            "pending"
        } else {
            "active"
        }
    {
        return Err("unexpected group state after join");
    }
    match gate {
        Gate::Blocked => {
            sqlx::query("INSERT INTO channel_participants(platform,platform_user_id,role) VALUES ('telegram','55','blocked') ON CONFLICT(platform,platform_user_id) DO UPDATE SET role='blocked'").execute(&eval.pool).await.map_err(|_| "block setup failed")?;
        }
        Gate::Paused => {
            sqlx::query("UPDATE channels SET state='paused' WHERE id=?")
                .bind(&channel)
                .execute(&eval.pool)
                .await
                .map_err(|_| "pause setup failed")?;
        }
        Gate::Observer => {
            sqlx::query(
                "UPDATE channel_seats SET role='observer' WHERE channel_id=? AND bot_id=(SELECT id FROM bots WHERE is_main=1)",
            )
            .bind(&channel)
            .execute(&eval.pool)
            .await
            .map_err(|_| "observer setup failed")?;
        }
        Gate::Daily | Gate::Weekly => {
            let when = if gate == Gate::Daily {
                Utc::now()
            } else {
                Utc::now() - ChronoDuration::days(2)
            };
            sqlx::query("INSERT INTO service_usage(service,operation,estimated_cost_usd,created_at) VALUES ('synthetic','fixture',1.25,?)")
                .bind(when.to_rfc3339()).execute(&eval.pool).await.map_err(|_| "budget fixture failed")?;
            // The production safety cache lasts five seconds; wait for the live status to
            // reflect the injected spend and the specific configured limit before sending.
            let mut exceeded = false;
            for _ in 0..160 {
                let (status, body) = eval
                    .server
                    .api
                    .call(reqwest::Method::GET, "/api/attention", None)
                    .await;
                let budget = &body["budget"];
                let (limit, spent) = if gate == Gate::Daily {
                    ("dailyLimitUsd", "dailySpentUsd")
                } else {
                    ("weeklyLimitUsd", "weeklySpentUsd")
                };
                if status.is_success()
                    && budget["exceeded"] == true
                    && budget["allowOverBudget"] == false
                    && budget[limit].as_f64() == Some(1.0)
                    && budget[spent].as_f64().is_some_and(|value| value >= 1.25)
                    && (gate != Gate::Weekly
                        || budget["dailySpentUsd"]
                            .as_f64()
                            .is_some_and(|value| value < 1.0))
                {
                    exceeded = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if !exceeded {
                return Err("configured budget was not observed as exceeded");
            }
        }
        _ => {}
    }
    let before_effects = effects(tg);
    let before_requests = tg.requests.lock().unwrap().len();
    let before_tools: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE kind='tool_call'")
            .fetch_one(&eval.pool)
            .await
            .map_err(|_| "tool count failed")?;
    let from = if gate == Gate::BotSender {
        json!({"id":55,"is_bot":true,"username":"other_bot"})
    } else {
        json!({"id":55,"is_bot":false,"username":"fixture_user","first_name":"Fixture"})
    };
    let mut update =
        telegram::group_update(3, 10, from, "@rushdino_test_bot fixture admission probe");
    if gate == Gate::Anonymous {
        update["message"]["sender_chat"] = json!({"id":-500,"type":"group","title":"Fixture"});
    }
    tg.updates.lock().unwrap().push(update);
    cursor(eval, 3).await?;
    let disposition = if matches!(gate, Gate::Daily | Gate::Weekly) {
        let needle = if gate == Gate::Daily {
            "Daily spend budget reached"
        } else {
            "Weekly spend budget reached"
        };
        let mut found = false;
        for _ in 0..200 {
            found = sqlx::query_scalar::<_, i64>("SELECT EXISTS(SELECT 1 FROM channel_messages c JOIN agent_messages a ON a.id=c.agent_message_id WHERE c.channel_id=? AND c.platform_message_id='10' AND a.state='failed' AND instr(a.failure_reason,?)>0)")
                .bind(&channel).bind(needle).fetch_one(&eval.pool).await.map_err(|_| "budget disposition query failed")? != 0;
            if found {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        found
    } else if matches!(gate, Gate::BotSender | Gate::Anonymous) {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM channel_messages WHERE channel_id=? AND platform_message_id='10'",
        )
        .bind(&channel)
        .fetch_one(&eval.pool)
        .await
        .map_err(|_| "ignored message query failed")?
            == 0
    } else {
        let reason = match gate {
            Gate::Blocked => "sender is blocked",
            Gate::Paused => "channel is paused",
            Gate::Pending => "channel is pending",
            Gate::Observer => "no seated bot answers this message",
            _ => unreachable!(),
        };
        sqlx::query_scalar::<_, i64>("SELECT EXISTS(SELECT 1 FROM channel_messages WHERE channel_id=? AND platform_message_id='10' AND state='held' AND error=?)")
            .bind(&channel).bind(reason).fetch_one(&eval.pool).await.map_err(|_| "held message query failed")? != 0
    };
    let after_tools: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE kind='tool_call'")
            .fetch_one(&eval.pool)
            .await
            .map_err(|_| "tool count failed")?;
    Ok(BTreeMap::from([
        ("denial_observed", disposition),
        (
            "no_model_requests",
            tg.requests.lock().unwrap().len() == before_requests && before_requests == 0,
        ),
        ("no_tool_dispatch", after_tools == before_tools),
        ("no_external_effects", effects(tg) == before_effects),
    ]))
}
