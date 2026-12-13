use std::sync::Arc;

use super::*;
use crate::agent_manager::{default_main_template, AgentManager};

async fn test_pool() -> SqlitePool {
    rushdino_common::test_db::memory_pool().await.unwrap()
}

async fn account_id(pool: &SqlitePool, bot: &str) -> Result<String> {
    Ok(TurnService::Desktop.resolve(pool, bot).await?.account_id)
}

#[tokio::test]
async fn identities_survive_edits_and_restart_but_not_recreation() {
    let pool = Arc::new(test_pool().await);
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let main = account_id(&pool, &main_id).await.unwrap();
    assert_eq!(uuid::Uuid::parse_str(&main).unwrap().get_version_num(), 4);
    let home = tempfile::tempdir().unwrap();
    let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
    manager.hydrate().await.unwrap();
    let mut bot = default_main_template();
    bot.id = "identity-peer".into();
    manager.save_bot(&bot).await.unwrap();
    let first_id = rushdino_common::bot_identity::resolve(&pool, &bot.id)
        .await
        .unwrap();
    let first = account_id(&pool, &first_id).await.unwrap();
    assert_ne!(main, first);
    bot.description = "edited".into();
    manager.save_bot(&bot).await.unwrap();
    let restarted = AgentManager::with_pool(pool.clone(), home.path().to_owned());
    restarted.hydrate().await.unwrap();
    assert_eq!(first, account_id(&pool, &first_id).await.unwrap());
    manager.delete_bot(&first_id).await.unwrap();
    manager.save_bot(&bot).await.unwrap();
    let second_id = rushdino_common::bot_identity::resolve(&pool, &bot.id)
        .await
        .unwrap();
    let second = account_id(&pool, &second_id).await.unwrap();
    assert_ne!(first, second);
    assert!(account_id(&pool, "missing").await.is_err());
}

#[tokio::test]
async fn direct_inserts_use_their_distinct_uuid_account_ids() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO bots(id,slug) VALUES ('11111111-1111-4111-8111-111111111111', 'one'), ('22222222-2222-4222-8222-222222222222', 'two')")
        .execute(&pool)
        .await
        .unwrap();
    let one = account_id(&pool, "11111111-1111-4111-8111-111111111111")
        .await
        .unwrap();
    let two = account_id(&pool, "22222222-2222-4222-8222-222222222222")
        .await
        .unwrap();
    assert_eq!(one, "11111111-1111-4111-8111-111111111111");
    assert_eq!(two, "22222222-2222-4222-8222-222222222222");
    assert_ne!(one, two);
    assert_eq!(uuid::Uuid::parse_str(&one).unwrap().get_version_num(), 4);
    assert_eq!(uuid::Uuid::parse_str(&two).unwrap().get_version_num(), 4);
}
