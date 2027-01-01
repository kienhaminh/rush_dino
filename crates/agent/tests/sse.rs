use rushdino_agent::provider::sse::{SseEvent, SseParser};

#[test]
fn parses_split_chunks_crlf_comments_and_multiline_data() {
    let mut parser = SseParser::new();

    assert!(parser.push(b": keepalive\r\nevent: delta\r\n").is_empty());
    let first = parser.push(b"data: line1\r\ndata: line2\r\n\r\ndata: [DO");
    assert_eq!(
        first,
        vec![SseEvent {
            event: Some("delta".into()),
            data: "line1\nline2".into(),
        }]
    );

    let second = parser.push(b"NE]");
    assert!(second.is_empty());

    let tail = parser.finish().expect("trailing event should flush");
    assert_eq!(
        tail,
        SseEvent {
            event: None,
            data: "[DONE]".into(),
        }
    );
}
