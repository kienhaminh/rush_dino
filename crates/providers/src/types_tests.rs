use super::*;

#[tokio::test]
async fn collect_rejects_stream_closed_before_terminal_chunk() {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    tx.send(ChatChunk::text("partial answer")).await.unwrap();
    drop(tx);
    assert!(ChatResponse::collect(rx).await.is_err());
}
