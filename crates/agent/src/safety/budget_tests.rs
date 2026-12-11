use chrono::Utc;
use rushdino_common::{config::LimitsConfig, AppError};

#[tokio::test]
async fn spend_budget_blocks_until_over_budget_override_enabled() {
    let safety = crate::safety::test_safety().await;
    sqlx::query(
        "INSERT INTO service_usage (service, operation, estimated_cost_usd, created_at) \
         VALUES ('tinyfish', 'search', 1.25, ?1)",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(&safety.pool)
    .await
    .unwrap();

    safety.set_limits(LimitsConfig {
        daily_budget_usd: Some(1.0),
        weekly_budget_usd: Some(5.0),
        allow_over_budget: false,
        ..Default::default()
    });

    let status = safety.budget_status().await.unwrap();
    assert!(status.exceeded);
    assert!(status.warning);
    let err = safety.check_spend_budget().await.unwrap_err();
    assert!(
        matches!(
            err,
            AppError::Refused {
                code: "budget_exceeded",
                ..
            }
        ),
        "{err:?}"
    );

    safety.set_limits(LimitsConfig {
        daily_budget_usd: Some(1.0),
        allow_over_budget: true,
        ..Default::default()
    });
    assert!(safety.check_spend_budget().await.is_ok());
}
