use std::sync::Arc;

use super::*;
use crate::agent_manager::{default_main_template, AgentManager};

async fn account_id(pool: &SqlitePool, bot: &str) -> Result<String> {
    Ok(TurnService::Desktop.resolve(pool, bot).await?.account_id)
}

#[tokio::test]
async fn identities_survive_edits_and_restart_but_not_recreation() {
    let pool = Arc::new(SqlitePool::connect("sqlite::memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let main = account_id(&pool, "main").await.unwrap();
    assert_eq!(uuid::Uuid::parse_str(&main).unwrap().get_version_num(), 4);
    let home = tempfile::tempdir().unwrap();
    let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
    manager.hydrate().await.unwrap();
    let mut bot = default_main_template();
    bot.name = "identity-peer".into();
    manager.save_bot(&bot).await.unwrap();
    let first = account_id(&pool, &bot.name).await.unwrap();
    assert_ne!(main, first);
    bot.description = "edited".into();
    manager.save_bot(&bot).await.unwrap();
    let restarted = AgentManager::with_pool(pool.clone(), home.path().to_owned());
    restarted.hydrate().await.unwrap();
    assert_eq!(first, account_id(&pool, &bot.name).await.unwrap());
    manager.delete_bot(&bot.name).await.unwrap();
    manager.save_bot(&bot).await.unwrap();
    let second = account_id(&pool, &bot.name).await.unwrap();
    assert_ne!(first, second);
    assert!(account_id(&pool, "missing").await.is_err());
}

#[tokio::test]
async fn direct_inserts_also_receive_distinct_account_ids() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO bots(id) VALUES ('one'), ('two')")
        .execute(&pool)
        .await
        .unwrap();
    let one = account_id(&pool, "one").await.unwrap();
    let two = account_id(&pool, "two").await.unwrap();
    assert_ne!(one, two);
    assert_eq!(uuid::Uuid::parse_str(&one).unwrap().get_version_num(), 4);
    assert_eq!(uuid::Uuid::parse_str(&two).unwrap().get_version_num(), 4);
}
