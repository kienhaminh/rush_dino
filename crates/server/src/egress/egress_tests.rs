use std::sync::Arc;

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

use super::*;

/// A host that answers each connection with what it received, after `reply`.
async fn echo_host(reply: &'static [u8]) -> (u16, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sent, received) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let sent = sent.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0_u8; 4096];
                let read = stream.read(&mut buffer).await.unwrap();
                buffer.truncate(read);
                stream.write_all(reply).await.unwrap();
                stream.write_all(&buffer).await.unwrap();
                let _ = sent.send(buffer);
            });
        }
    });
    (port, received)
}

async fn started() -> (Arc<SqlitePool>, Arc<EgressProxy>, CancellationToken) {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let proxy = Arc::new(EgressProxy::with_enabled(pool.clone(), true));
    let cancel = CancellationToken::new();
    let running = proxy.clone();
    let token = cancel.clone();
    tokio::spawn(async move { running.run(token).await });
    for _ in 0..100 {
        if proxy.state.lock().await.cancel.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    (pool, proxy, cancel)
}

fn port_of(env: &[(String, String)]) -> u16 {
    let url = &env
        .iter()
        .find(|(name, _)| name == "HTTPS_PROXY")
        .unwrap()
        .1;
    url.rsplit(':').next().unwrap().parse().unwrap()
}

async fn read_all(stream: &mut TcpStream) -> String {
    let mut text = Vec::new();
    stream.read_to_end(&mut text).await.unwrap();
    String::from_utf8(text).unwrap()
}

#[tokio::test]
async fn a_tunnel_reaches_its_host_and_is_recorded_for_its_bot() {
    let (pool, proxy, cancel) = started().await;
    let (host_port, mut received) = echo_host(b"hello ").await;
    let env = proxy.env_for("bot-a").await;
    assert_eq!(env.len(), 6);
    assert_eq!(port_of(&env), port_of(&proxy.env_for("bot-a").await));
    assert_ne!(port_of(&env), port_of(&proxy.env_for("bot-b").await));

    let mut client = TcpStream::connect(("127.0.0.1", port_of(&env)))
        .await
        .unwrap();
    client
        .write_all(format!("CONNECT 127.0.0.1:{host_port} HTTP/1.1\r\n\r\nping").as_bytes())
        .await
        .unwrap();
    let answer = read_all(&mut client).await;
    assert_eq!(
        answer,
        "HTTP/1.1 200 Connection Established\r\n\r\nhello ping"
    );
    assert_eq!(received.recv().await.unwrap(), b"ping");

    let hosts = list(&pool, Some("bot-a"), None, 10).await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].host, "127.0.0.1");
    assert_eq!(hosts[0].port, i64::from(host_port));
    assert_eq!(hosts[0].verdict, "private");
    let events = rushdino_common::security_log::list(&pool, Some("egress_new_host"), None, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].actor_id, "bot-a");
    assert_eq!(events[0].subject, format!("127.0.0.1:{host_port}"));
    cancel.cancel();
}

#[tokio::test]
async fn a_plain_request_is_sent_in_origin_form_and_later_connections_are_counted() {
    let (pool, proxy, cancel) = started().await;
    let (host_port, mut received) =
        echo_host(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").await;
    let port = port_of(&proxy.env_for("bot-a").await);
    for _ in 0..3 {
        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        client
            .write_all(
                format!(
                    "GET http://localhost:{host_port}/x HTTP/1.1\r\nHost: localhost:{host_port}\r\n\
                     Proxy-Connection: keep-alive\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let answer = read_all(&mut client).await;
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        let sent = String::from_utf8(received.recv().await.unwrap()).unwrap();
        assert_eq!(
            sent,
            format!("GET /x HTTP/1.1\r\nHost: localhost:{host_port}\r\nConnection: close\r\n\r\n")
        );
    }
    proxy.flush().await;
    let hosts = list(&pool, None, None, 10).await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].host, "localhost");
    assert_eq!(hosts[0].connections, 3);
    // One event for the first sighting, none for the next two.
    let events = rushdino_common::security_log::list(&pool, None, None, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    cancel.cancel();
}

#[tokio::test]
async fn a_host_that_cannot_be_reached_gets_a_bad_gateway_and_no_record() {
    let (pool, proxy, cancel) = started().await;
    let closed = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let closed_port = closed.local_addr().unwrap().port();
    drop(closed);
    let port = port_of(&proxy.env_for("bot-a").await);
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(format!("CONNECT 127.0.0.1:{closed_port} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    assert!(read_all(&mut client)
        .await
        .starts_with("HTTP/1.1 502 Bad Gateway"));
    assert!(list(&pool, None, None, 10).await.unwrap().is_empty());
    cancel.cancel();
}

#[tokio::test]
async fn no_proxy_is_offered_while_it_is_off_or_stopped() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let off = EgressProxy::with_enabled(pool.clone(), false);
    assert!(off.env_for("bot-a").await.is_empty());
    off.run(CancellationToken::new()).await;
    assert!(off.env_for("bot-a").await.is_empty());

    let (_, proxy, cancel) = started().await;
    let port = port_of(&proxy.env_for("bot-a").await);
    cancel.cancel();
    for _ in 0..100 {
        if proxy.state.lock().await.cancel.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(proxy.env_for("bot-a").await.is_empty());
    // The bot's port closed with it.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}
