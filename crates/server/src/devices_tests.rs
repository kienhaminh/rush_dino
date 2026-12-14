use std::sync::Arc;

use ed25519_dalek::SigningKey;

use super::*;

async fn registry() -> DeviceRegistry {
    let pool = rushdino_common::test_db::memory_pool()
        .await
        .expect("test database");
    DeviceRegistry::load(Arc::new(pool)).await.expect("load")
}

fn key(seed: u8) -> VerifyingKey {
    SigningKey::from_bytes(&[seed; 32]).verifying_key()
}

fn refusal_code(error: AppError) -> &'static str {
    match error {
        AppError::Refused { code, .. } => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn a_connect_code_registers_one_device_once() {
    let registry = registry().await;
    let (token, ttl) = registry.create_code(CodeSource::Cli).await.unwrap();
    assert_eq!(ttl, CONNECT_CODE_TTL_SECS);

    let device = registry.redeem(&token, "MacBook", &key(1)).await.unwrap();
    assert_eq!(registry.key_of(&device.id), Some(key(1)));
    // A lost response can be retried only by the key that used the code.
    assert_eq!(
        registry
            .redeem(&token, "MacBook", &key(1))
            .await
            .unwrap()
            .id,
        device.id
    );
    assert_eq!(
        refusal_code(registry.redeem(&token, "Thief", &key(2)).await.unwrap_err()),
        "connect_code_invalid"
    );
    assert_eq!(
        refusal_code(
            registry
                .redeem("never-issued-token-abcdef", "Guess", &key(3))
                .await
                .unwrap_err()
        ),
        "connect_code_invalid"
    );
    assert_eq!(registry.list().await.unwrap().len(), 1);
    registry.revoke(&device.id).await.unwrap();
    assert_eq!(
        refusal_code(
            registry
                .redeem(&token, "MacBook", &key(1))
                .await
                .unwrap_err()
        ),
        "connect_code_invalid"
    );
}

#[tokio::test]
async fn a_new_code_retires_the_unused_one_but_not_the_setup_code() {
    let registry = registry().await;
    registry
        .accept_setup_code("railway-setup-code-0123456789")
        .await
        .unwrap();
    let (first, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    let (second, _) = registry.create_code(CodeSource::Desktop).await.unwrap();
    assert_eq!(
        refusal_code(registry.redeem(&first, "A", &key(1)).await.unwrap_err()),
        "connect_code_invalid"
    );
    registry.redeem(&second, "B", &key(2)).await.unwrap();
    registry
        .redeem("railway-setup-code-0123456789", "C", &key(3))
        .await
        .unwrap();
}

#[tokio::test]
async fn railway_startup_retires_only_unused_persistent_setup_codes() {
    let registry = registry().await;
    let old = "legacy-setup-code-0123456789";
    let used = "used-setup-code-012345678901";
    let offered = "new-setup-code-0123456789012";
    registry
        .configure_setup_code(false, Some(old))
        .await
        .unwrap();
    registry
        .configure_setup_code(false, Some(used))
        .await
        .unwrap();
    registry.redeem(used, "Used", &key(1)).await.unwrap();
    let (transient, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    registry
        .configure_setup_code(true, Some(offered))
        .await
        .unwrap();
    assert!(registry.redeem(old, "Old", &key(2)).await.is_err());
    assert!(registry.redeem(offered, "Offered", &key(2)).await.is_err());
    registry
        .redeem(&transient, "Transient", &key(2))
        .await
        .unwrap();
    registry
        .configure_setup_code(false, Some(used))
        .await
        .unwrap();
    assert!(registry.redeem(used, "Replay", &key(3)).await.is_err());
    registry
        .configure_setup_code(false, Some(offered))
        .await
        .unwrap();
    registry.redeem(offered, "Docker", &key(3)).await.unwrap();
}

#[tokio::test]
async fn a_used_setup_code_stays_used_after_a_restart() {
    let registry = registry().await;
    let setup = "railway-setup-code-0123456789";
    registry.accept_setup_code(setup).await.unwrap();
    registry.redeem(setup, "First", &key(1)).await.unwrap();
    // A restart with the variable still set accepts it again: it must stay used.
    registry.accept_setup_code(setup).await.unwrap();
    assert_eq!(
        refusal_code(registry.redeem(setup, "Second", &key(2)).await.unwrap_err()),
        "connect_code_invalid"
    );
    // A malformed variable is ignored, not an error.
    registry.accept_setup_code("short").await.unwrap();
}

#[tokio::test]
async fn an_expired_code_is_refused() {
    let registry = registry().await;
    let (token, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    sqlx::query("UPDATE operator_connect_codes SET expires_at = 1")
        .execute(registry.pool.as_ref())
        .await
        .unwrap();
    assert_eq!(
        refusal_code(registry.redeem(&token, "Late", &key(1)).await.unwrap_err()),
        "connect_code_invalid"
    );
}

#[tokio::test]
async fn a_used_code_cannot_recover_a_registration_after_expiry() {
    let registry = registry().await;
    let (token, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    registry.redeem(&token, "Mac", &key(1)).await.unwrap();
    sqlx::query("UPDATE operator_connect_codes SET expires_at = 1")
        .execute(registry.pool.as_ref())
        .await
        .unwrap();
    assert_eq!(
        refusal_code(registry.redeem(&token, "Mac", &key(1)).await.unwrap_err()),
        "connect_code_invalid"
    );
}

#[tokio::test]
async fn revoking_stops_the_key_and_it_cannot_come_back() {
    let registry = registry().await;
    let device = registry.register("Laptop", &key(1)).await.unwrap();
    // Registering the same live key again is the same device.
    assert_eq!(
        registry.register("Laptop again", &key(1)).await.unwrap().id,
        device.id
    );
    let revoked = registry.revoke(&device.id).await.unwrap();
    assert!(revoked.revoked_at.is_some());
    assert_eq!(registry.key_of(&device.id), None);
    assert_eq!(
        refusal_code(registry.register("Laptop", &key(1)).await.unwrap_err()),
        "device_revoked"
    );
    // A reload from the database keeps it revoked.
    let reloaded = DeviceRegistry::load(registry.pool.clone()).await.unwrap();
    assert_eq!(reloaded.key_of(&device.id), None);
    assert_eq!(reloaded.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_new_code_reuses_the_key_but_same_name_does_not_merge_devices() {
    let registry = registry().await;
    let (first, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    let original = registry.redeem(&first, "Mac", &key(1)).await.unwrap();
    let (second, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    assert_eq!(
        registry.redeem(&second, "Mac", &key(1)).await.unwrap().id,
        original.id
    );
    let (third, _) = registry.create_code(CodeSource::Cli).await.unwrap();
    assert_ne!(
        registry.redeem(&third, "Mac", &key(2)).await.unwrap().id,
        original.id
    );
    assert_eq!(registry.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn names_are_checked_and_renames_stick() {
    let registry = registry().await;
    assert_eq!(
        refusal_code(registry.register("  ", &key(1)).await.unwrap_err()),
        "invalid_device_name"
    );
    let device = registry.register("Laptop", &key(1)).await.unwrap();
    assert_eq!(
        registry
            .rename(&device.id, " Work laptop ")
            .await
            .unwrap()
            .name,
        "Work laptop"
    );
    assert!(matches!(
        registry.rename("dev_00000000000000000000", "x").await,
        Err(AppError::NotFound(_))
    ));
}
