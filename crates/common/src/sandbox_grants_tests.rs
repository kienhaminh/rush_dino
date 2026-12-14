use sqlx::sqlite::SqlitePoolOptions;

use super::*;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::run_migrations(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn grants_are_kept_per_bot_and_logged_once() {
    let pool = pool().await;
    let reason = "the operator asked to call the weather API";
    assert!(grant(
        &pool,
        "scout",
        GrantKind::Host,
        "api.weather.example",
        GrantedBy::Reviewer,
        reason
    )
    .await
    .unwrap());
    assert!(!grant(
        &pool,
        "scout",
        GrantKind::Host,
        "api.weather.example",
        GrantedBy::Reviewer,
        reason
    )
    .await
    .unwrap());
    grant(
        &pool,
        "scout",
        GrantKind::Path,
        "/home/me/code/app",
        GrantedBy::Operator,
        "",
    )
    .await
    .unwrap();
    assert_eq!(
        host_grant(&pool, "scout", "api.weather.example")
            .await
            .unwrap(),
        Some("api.weather.example".to_owned())
    );
    assert_eq!(
        host_grant(&pool, "other", "api.weather.example")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        values(&pool, "scout", GrantKind::Path).await.unwrap(),
        vec!["/home/me/code/app".to_owned()]
    );
    let logged = security_log::list(&pool, Some("sandbox_widened"), None, 10)
        .await
        .unwrap();
    assert_eq!(logged.len(), 2);

    assert!(
        revoke(&pool, "scout", GrantKind::Host, "api.weather.example")
            .await
            .unwrap()
    );
    assert!(
        !revoke(&pool, "scout", GrantKind::Host, "api.weather.example")
            .await
            .unwrap()
    );
    assert_eq!(
        host_grant(&pool, "scout", "api.weather.example")
            .await
            .unwrap(),
        None
    );
    assert_eq!(list(&pool, None).await.unwrap().len(), 1);
    assert_eq!(
        security_log::list(&pool, Some("sandbox_grant_removed"), None, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(security_log::verify(&pool).await.unwrap().broken_at, None);
}

#[test]
fn a_wildcard_host_grant_covers_subdomains_only() {
    assert!(host_matches("*.example.com", "api.example.com"));
    assert!(host_matches("*.example.com", "a.b.example.com"));
    assert!(!host_matches("*.example.com", "example.com"));
    assert!(!host_matches("*.example.com", "badexample.com"));
    assert!(host_matches("example.com", "example.com"));
    assert!(!host_matches("example.com", "api.example.com"));
}
