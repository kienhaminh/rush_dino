use std::{sync::Arc, time::Duration};

use rushdino_common::db::open_and_migrate;

use super::*;
use crate::{
    background_processes::{Launch, WaitQuery},
    caller::Caller,
};

fn main_caller() -> Caller {
    Caller {
        actor: MAIN_BOT_ID.to_owned(),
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
        guard_home: None,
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
    assert_eq!(wake.to_agent, MAIN_BOT_ID);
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
