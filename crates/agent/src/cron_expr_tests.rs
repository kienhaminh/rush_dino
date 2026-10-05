use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use super::CronExpr;

#[test]
fn cron_respects_timezone() {
    // 2026-03-13 22:30 UTC = 2026-03-14 07:30 KST (Asia/Seoul is UTC+9)
    let now = DateTime::parse_from_rfc3339("2026-03-13T22:30:00Z")
        .expect("parse now")
        .with_timezone(&Utc);
    let tz: Tz = "Asia/Seoul".parse().unwrap();

    // Cron: run at 8:00 KST = 23:00 UTC
    let next = CronExpr::parse("0 8 * * *")
        .unwrap()
        .next_after(now, tz)
        .expect("next cron");
    assert_eq!(next.to_rfc3339(), "2026-03-13T23:00:00+00:00");

    // Same cron with UTC timezone — 8:00 UTC is next day
    let utc_tz: Tz = "UTC".parse().unwrap();
    let next_utc = CronExpr::parse("0 8 * * *")
        .unwrap()
        .next_after(now, utc_tz)
        .expect("next cron utc");
    assert_eq!(next_utc.to_rfc3339(), "2026-03-14T08:00:00+00:00");
}
