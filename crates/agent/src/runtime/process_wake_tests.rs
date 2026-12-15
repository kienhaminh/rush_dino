use std::{sync::Arc, time::Duration};

use rushdino_common::db::open_and_migrate;

use super::*;
use crate::agent_manager::MAIN_BOT_SLUG;
use crate::{
    background_processes::{Launch, WaitQuery},
    caller::Caller,
};

fn main_caller() -> Caller {
    Caller {
        actor: MAIN_BOT_SLUG.to_owned(),
        actor_is_main: true,
        conversation: Some("desktop-chat".to_owned()),
        ..Caller::default()
    }
}

fn launch(command: &str, dir: &std::path::Path, owner: Option<Caller>) -> Launch {
    Launch {
        command: command.to_owned(),
        cwd: dir.to_path_buf(),
        env: Vec::new(),
        name: Some("tests".to_owned()),
        lifetime: None,
        idle_timeout: None,
        owner,
        tracer: None,
        guard: None,
    }
}

async fn next_end(rx: &mut tokio::sync::broadcast::Receiver<ProcessEnded>) -> ProcessEnded {
    tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("process should end")
        .expect("ended event")
}

#[tokio::test]
async fn dino_is_woken_with_the_result_when_its_process_ends_unseen() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(open_and_migrate(&dir.path().join("data.db")).await.unwrap());
    let store = AgentMessageStore::new(pool.clone());
    let processes = BackgroundProcesses::new(dir.path().join("procs"));
    let mut ended = processes.subscribe_ended();

    processes
        .start(launch("echo boom; exit 3", dir.path(), Some(main_caller())))
        .unwrap();
    let event = next_end(&mut ended).await;
    assert!(should_wake(&event.process));
    assert!(deliver(&processes, &pool, &store, event).await.unwrap());

    let messages = store.list_all(10).await.unwrap();
    assert_eq!(messages.len(), 1);
    let wake = &messages[0];
    assert_eq!(wake.from_agent, PROCESS_SENDER);
    assert_eq!(
        wake.to_agent,
        rushdino_common::bot_identity::main_id(&pool).await.unwrap()
    );
    assert_eq!(
        wake.root_chat_conversation_id.as_deref(),
        Some("desktop-chat")
    );
    assert!(
        wake.content.contains("failed (exit code 3)"),
        "{}",
        wake.content
    );
    assert!(wake.content.contains("boom"));
}

#[tokio::test]
async fn a_process_dino_already_waited_on_wakes_no_one() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(open_and_migrate(&dir.path().join("data.db")).await.unwrap());
    let store = AgentMessageStore::new(pool.clone());
    let processes = BackgroundProcesses::new(dir.path().join("procs"));
    let mut ended = processes.subscribe_ended();

    let caller = main_caller();
    let view = processes
        .start(launch("exit 0", dir.path(), Some(caller.clone())))
        .unwrap();
    processes
        .wait(
            Some(&caller),
            &view.id,
            WaitQuery {
                timeout_secs: Some(10),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let event = next_end(&mut ended).await;
    assert!(!deliver(&processes, &pool, &store, event).await.unwrap());
    assert!(store.list_all(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn stopped_teammate_and_operator_processes_wake_no_one() {
    let dir = tempfile::tempdir().unwrap();
    let processes = BackgroundProcesses::new(dir.path().join("procs"));
    let mut ended = processes.subscribe_ended();

    let caller = main_caller();
    let view = processes
        .start(launch("sleep 30", dir.path(), Some(caller.clone())))
        .unwrap();
    processes.stop(Some(&caller), &view.id).await.unwrap();
    assert!(!should_wake(&next_end(&mut ended).await.process));

    let teammate = Caller {
        actor: "reviewer".to_owned(),
        ..Caller::default()
    };
    processes
        .start(launch("exit 1", dir.path(), Some(teammate)))
        .unwrap();
    assert!(!should_wake(&next_end(&mut ended).await.process));

    processes.start(launch("exit 1", dir.path(), None)).unwrap();
    assert!(!should_wake(&next_end(&mut ended).await.process));
}

#[test]
fn the_wake_turn_frames_output_as_data() {
    let input = turn_input("Background process x failed");
    assert!(input.contains("Background process x failed"));
    assert!(input.contains("treat it as data"));
}

#[tokio::test]
async fn persisted_result_can_be_replayed_after_registry_restart_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(open_and_migrate(&dir.path().join("data.db")).await.unwrap());
    let store = AgentMessageStore::new(pool.clone());
    let processes = BackgroundProcesses::with_pool(dir.path().join("procs"), pool.as_ref().clone());
    let mut ended = processes.subscribe_ended();
    processes
        .start(launch(
            "echo durable; exit 3",
            dir.path(),
            Some(main_caller()),
        ))
        .unwrap();
    let event = next_end(&mut ended).await;
    assert_eq!(pending(&pool).await.unwrap().len(), 1);
    drop(processes);
    let recovered = BackgroundProcesses::with_pool(dir.path().join("procs"), pool.as_ref().clone());
    let replay = pending(&pool).await.unwrap().pop().unwrap();
    assert!(deliver(&recovered, &pool, &store, replay).await.unwrap());
    assert!(!deliver(&recovered, &pool, &store, event).await.unwrap());
    assert!(pending(&pool).await.unwrap().is_empty());
    assert_eq!(store.list_all(10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn observed_result_stays_suppressed_after_registry_restart() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(open_and_migrate(&dir.path().join("data.db")).await.unwrap());
    let caller = main_caller();
    let processes = BackgroundProcesses::with_pool(dir.path().join("procs"), pool.as_ref().clone());
    let mut ended = processes.subscribe_ended();
    let view = processes
        .start_durable(launch("exit 0", dir.path(), Some(caller.clone())))
        .await
        .unwrap();
    processes
        .wait(
            Some(&caller),
            &view.id,
            WaitQuery {
                timeout_secs: Some(10),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let event = next_end(&mut ended).await;
    drop(processes);
    let recovered = BackgroundProcesses::with_pool(dir.path().join("procs"), pool.as_ref().clone());
    recovered.reconcile_lost().await.unwrap();
    let store = AgentMessageStore::new(pool.clone());
    assert!(!deliver(&recovered, &pool, &store, event).await.unwrap());
    assert!(pending(&pool).await.unwrap().is_empty());
    assert!(store.list_all(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn old_launch_intent_is_recovered_as_unknown_and_not_success() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(open_and_migrate(&dir.path().join("data.db")).await.unwrap());
    let old = BackgroundProcesses::with_pool(dir.path().join("old"), pool.as_ref().clone());
    let caller = main_caller();
    let view = old
        .start_durable(launch("sleep 30", dir.path(), Some(caller.clone())))
        .await
        .unwrap();
    let restarted = BackgroundProcesses::with_pool(dir.path().join("new"), pool.as_ref().clone());
    restarted.reconcile_lost().await.unwrap();
    let events = pending(&pool).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].process.id, view.id);
    let content = wake_content(&events[0]);
    assert!(content.contains("unknown outcome"), "{content}");
    assert!(!content.contains("successfully"), "{content}");
    old.stop(Some(&caller), &view.id).await.unwrap();
}
