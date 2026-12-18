use super::*;
use crate::golden_eval::{starter_templates, GoldenSuite, TargetSurface};

async fn setup_pool() -> SqlitePool {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("../common/migrations")
        .run(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn suite_run_iteration_and_version_roundtrip() {
    let pool = setup_pool().await;
    let tpl = &starter_templates()[0];
    let (suite, fmt) =
        GoldenSuite::from_str_with_filename(&tpl.raw_text, Some(&tpl.filename)).unwrap();
    let rec = import_suite(&pool, &suite, fmt, &tpl.raw_text)
        .await
        .unwrap();
    assert_eq!(rec.core_count, 1);
    assert_eq!(rec.holdout_count, 1);
    assert_eq!(rec.near_miss_count, 1);
    assert_eq!(rec.invariant_count, 1);

    let cfg = HillClimbConfig::default();
    let run = create_run(&pool, &rec, "builder", TargetSurface::BotRules, None, &cfg)
        .await
        .unwrap();
    assert_eq!(run.status, "running");

    record_iteration(
        &pool,
        &run.id,
        0,
        "baseline",
        "builder",
        "bot_rules",
        None,
        "Check files first.",
        "",
        "Baseline",
        "",
        &[],
        Some(0.5),
        Some(0.5),
        Some(0.5),
        &[],
        &[],
        &[],
        0.12,
        400,
    )
    .await
    .unwrap();
    update_run_costs_and_diagnosis(
        &pool,
        &run.id,
        0.08,
        0.02,
        0.02,
        0.12,
        1200,
        Some(&["Bot needs source check rule.".to_owned()]),
    )
    .await
    .unwrap();
    update_run_progress(&pool, &run.id, 0, Some(0.5), Some(0.5), Some(0), 0.12)
        .await
        .unwrap();
    finish_run(&pool, &run.id, "completed", 0.12, None)
        .await
        .unwrap();

    let detail = get_run_detail(&pool, &run.id).await.unwrap();
    assert_eq!(detail.run.status, "completed");
    assert_eq!(detail.run.total_tokens, 1200);
    assert_eq!(detail.run.diagnosis.len(), 1);
    assert_eq!(detail.iterations.len(), 1);

    let ver = insert_prompt_version(
        &pool,
        &run.id,
        0,
        "builder",
        TargetSurface::BotRules,
        None,
        Some("bundle-1"),
        "before",
        "after",
        "h1",
        "h2",
    )
    .await
    .unwrap();
    assert!(ver.rolled_back_at.is_none());
    assert_eq!(
        list_versions_by_bundle(&pool, "bundle-1")
            .await
            .unwrap()
            .len(),
        1
    );

    let rb = mark_version_rolled_back(&pool, &ver.id).await.unwrap();
    assert!(rb.rolled_back_at.is_some());

    delete_suite(&pool, &rec.id).await.unwrap();
    assert!(list_suites(&pool).await.unwrap().is_empty());
}
