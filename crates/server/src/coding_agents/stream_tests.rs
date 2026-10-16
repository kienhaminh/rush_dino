use super::*;
use tokio::io::AsyncWriteExt;

// A provider can produce an oversized frame or split JSON across hook polling ticks.
// Neither case may eat the subsequent lifecycle result or grow the buffer unboundedly.
#[tokio::test]
async fn cancelled_read_and_oversized_frame_preserve_the_next_record() {
    let (mut writer, reader) = tokio::io::duplex(4096);
    let mut stream = JsonLines::new(reader);
    writer.write_all(b"{\"type\":").await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(10), stream.next())
            .await
            .is_err()
    );
    writer.write_all(b"\"start\"}\n").await.unwrap();
    assert_eq!(
        stream.next().await.unwrap().unwrap().unwrap()["type"],
        "start"
    );
    let producer = tokio::spawn(async move {
        writer
            .write_all(&vec![b'x'; MAX_FRAME_BYTES + 10])
            .await
            .unwrap();
        writer.write_all(b"\n{\"type\":\"end\"}").await.unwrap();
    });
    assert!(stream.next().await.unwrap().unwrap().is_err());
    assert_eq!(
        stream.next().await.unwrap().unwrap().unwrap()["type"],
        "end"
    );
    assert!(stream.next().await.unwrap().is_none());
    producer.await.unwrap();
}
