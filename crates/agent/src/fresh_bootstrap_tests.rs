use std::sync::Arc;

use rushdino_common::{
    models::{Message, Role, DESKTOP_CONVERSATION_ID},
    test_db,
};

use super::*;
use crate::conversation::ConversationManager;

#[tokio::test]
async fn fresh_db_seeds_english_greeting_once_and_excludes_it_from_model_context() {
    let pool = Arc::new(test_db::memory_pool().await.expect("db"));
    let conversations = ConversationManager::new(pool.clone());
    conversations
        .create_user_conversation_with_id(DESKTOP_CONVERSATION_ID, "Desktop", "local", "desktop")
        .await
        .expect("desktop");

    assert!(seed_if_fresh(&pool).await.expect("first seed"));
    assert!(!seed_if_fresh(&pool).await.expect("second seed is no-op"));
    assert!(is_pending(&pool).await.expect("pending"));

    let display = conversations
        .display_messages(DESKTOP_CONVERSATION_ID)
        .await
        .expect("display");
    assert_eq!(display.len(), 1);
    assert_eq!(
        display[0].id,
        format!("notification:{WELCOME_NOTIFICATION_ID}")
    );
    assert_eq!(display[0].role, Role::Assistant);
    assert_eq!(display[0].content, DEFAULT_WELCOME_MESSAGE);

    let model_history = conversations
        .get_messages(DESKTOP_CONVERSATION_ID)
        .await
        .expect("model history");
    assert!(
        model_history.is_empty(),
        "greeting must never enter model history as a leading assistant turn"
    );
}

#[tokio::test]
async fn existing_db_with_messages_skips_greeting_and_marks_completed() {
    let pool = Arc::new(test_db::memory_pool().await.expect("db"));
    let conversations = ConversationManager::new(pool.clone());
    conversations
        .create_user_conversation_with_id(DESKTOP_CONVERSATION_ID, "Desktop", "local", "desktop")
        .await
        .expect("desktop");
    conversations
        .save_message(
            DESKTOP_CONVERSATION_ID,
            &Message::new("m1", Role::User, "existing message"),
        )
        .await
        .expect("save message");

    assert!(!seed_if_fresh(&pool).await.expect("seed existing"));
    assert!(!is_pending(&pool).await.expect("not pending"));
    let display = conversations
        .display_messages(DESKTOP_CONVERSATION_ID)
        .await
        .expect("display");
    assert_eq!(display.len(), 1);
    assert_eq!(display[0].id, "m1");
}

#[tokio::test]
async fn bootstrap_retires_after_max_turns_or_reset() {
    let pool = Arc::new(test_db::memory_pool().await.expect("db"));
    let conversations = ConversationManager::new(pool.clone());
    conversations
        .create_user_conversation_with_id(DESKTOP_CONVERSATION_ID, "Desktop", "local", "desktop")
        .await
        .expect("desktop");
    assert!(seed_if_fresh(&pool).await.expect("seed"));

    assert!(!record_turn_completed(&pool).await.expect("turn 1"));
    assert!(is_pending(&pool).await.expect("still pending after turn 1"));
    assert!(record_turn_completed(&pool).await.expect("turn 2 retires"));
    assert!(!is_pending(&pool).await.expect("retired after turn 2"));

    // Reset also clears the welcome bubble and keeps bootstrap retired.
    conversations
        .reset_conversation(DESKTOP_CONVERSATION_ID)
        .await
        .expect("reset");
    assert!(!seed_if_fresh(&pool).await.expect("no re-seed after reset"));
    assert!(conversations
        .display_messages(DESKTOP_CONVERSATION_ID)
        .await
        .expect("display after reset")
        .is_empty());
}
