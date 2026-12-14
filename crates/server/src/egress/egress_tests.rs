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
    assert!(env.iter().any(|(name, _)| name == "NO_PROXY"));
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

#[tokio::test]
async fn a_websocket_upgrade_through_plain_http_becomes_one_stream() {
    let (pool, proxy, cancel) = started().await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let host_port = listener.local_addr().unwrap().port();
    let host = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = vec![0_u8; 4096];
        let read = stream.read(&mut head).await.unwrap();
        let head = String::from_utf8_lossy(&head[..read]).into_owned();
        stream
            .write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                  Connection: Upgrade\r\n\r\n",
            )
            .await
            .unwrap();
        // After the switch, frames flow both ways on the same connection.
        let mut frame = [0_u8; 5];
        stream.read_exact(&mut frame).await.unwrap();
        stream.write_all(&frame).await.unwrap();
        head
    });
    let port = port_of(&proxy.env_for("bot-a").await);
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(
            format!(
                "GET http://127.0.0.1:{host_port}/socket HTTP/1.1\r\nHost: 127.0.0.1:{host_port}\r\n\
                 Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut answer = vec![0_u8; 4096];
    let read = client.read(&mut answer).await.unwrap();
    assert!(String::from_utf8_lossy(&answer[..read]).starts_with("HTTP/1.1 101"));
    client.write_all(b"frame").await.unwrap();
    let mut echoed = [0_u8; 5];
    client.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"frame");
    let head = host.await.unwrap();
    assert!(head.contains("Connection: Upgrade\r\n"), "{head}");
    assert!(!head.contains("Connection: close"), "{head}");
    assert_eq!(list(&pool, None, None, 10).await.unwrap().len(), 1);
    cancel.cancel();
}

#[test]
fn node_24_and_later_are_asked_to_send_fetch_through_the_proxy() {
    assert_eq!(parse_node_major("v24.11.1\n"), Some(24));
    assert_eq!(parse_node_major("v22.21.0"), Some(22));
    assert_eq!(parse_node_major("24.0.0"), None);
    let names = |node| {
        proxy_env(4000, node)
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
    };
    assert!(names(true).contains(&"NODE_USE_ENV_PROXY".to_owned()));
    assert!(!names(false).contains(&"NODE_USE_ENV_PROXY".to_owned()));
}

// Failure cases: a bot's command reaches a request bin, the cloud metadata address, a machine
// on the private network or a host nobody granted; or a refused host never reaches the bash
// result that could ask to widen.
#[tokio::test]
async fn refused_hosts_get_a_403_that_says_how_to_widen_and_reach_the_bots_result() {
    let (pool, proxy, cancel) = started().await;
    let since = std::time::Instant::now();
    let env = proxy.env_for("scout").await;
    for target in ["169.254.169.254:80", "10.1.2.3:443", "webhook.site:443"] {
        let mut client = TcpStream::connect(("127.0.0.1", port_of(&env)))
            .await
            .unwrap();
        client
            .write_all(format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let answer = read_all(&mut client).await;
        assert!(answer.starts_with("HTTP/1.1 403 "), "{target}: {answer}");
        assert!(answer.contains("stays blocked"), "{target}: {answer}");
    }
    assert_eq!(
        proxy.blocked_since("scout", since).await,
        vec!["169.254.169.254", "10.1.2.3", "webhook.site"]
    );
    assert!(proxy.blocked_since("other", since).await.is_empty());
    let logged = rushdino_common::security_log::list(&pool, Some("egress_blocked"), None, 10)
        .await
        .unwrap();
    assert_eq!(logged.len(), 3);
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM egress_hosts")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(rows, 0, "a refused host is not one the bot reached");
    cancel.cancel();
}

#[tokio::test]
async fn ssh_is_never_tunnelled_and_points_to_the_git_broker() {
    let (pool, proxy, cancel) = started().await;
    let since = std::time::Instant::now();
    let env = proxy.env_for("scout").await;
    let mut client = TcpStream::connect(("127.0.0.1", port_of(&env)))
        .await
        .unwrap();
    client
        .write_all(b"CONNECT github.com:22 HTTP/1.1\r\n\r\n")
        .await
        .unwrap();
    let answer = read_all(&mut client).await;
    assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
    assert!(answer.contains("`git_remote`"), "{answer}");
    assert!(
        proxy.blocked_since("scout", since).await.is_empty(),
        "widening a host does not open SSH"
    );
    let logged = rushdino_common::security_log::list(&pool, Some("egress_blocked"), None, 10)
        .await
        .unwrap();
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].subject, "github.com:22");
    cancel.cancel();
}

#[tokio::test]
async fn a_new_host_is_reached_only_once_granted_and_known_hosts_and_loopback_always() {
    use super::proxy::{decide, Decision};
    use super::verdict::Verdict;
    use rushdino_common::sandbox_grants::{grant, GrantKind, GrantedBy};
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let public: Vec<std::net::IpAddr> = vec!["93.184.215.14".parse().unwrap()];
    let loopback: Vec<std::net::IpAddr> = vec!["127.0.0.1".parse().unwrap()];
    assert_eq!(
        decide(&pool, "scout", "github.com", &public).await,
        Decision::Allow(Verdict::Known)
    );
    assert_eq!(
        decide(&pool, "scout", "localhost", &loopback).await,
        Decision::Allow(Verdict::Private)
    );
    assert!(matches!(
        decide(&pool, "scout", "api.weather.example", &public).await,
        Decision::Refuse(_)
    ));
    grant(
        &pool,
        "scout",
        GrantKind::Host,
        "api.weather.example",
        GrantedBy::Reviewer,
        "the operator asked for the forecast",
    )
    .await
    .unwrap();
    assert_eq!(
        decide(&pool, "scout", "api.weather.example", &public).await,
        Decision::Allow(Verdict::New)
    );
    assert!(matches!(
        decide(&pool, "other-bot", "api.weather.example", &public).await,
        Decision::Refuse(_)
    ));
    // A grant never opens a private address or a request bin.
    grant(
        &pool,
        "scout",
        GrantKind::Host,
        "intranet.example",
        GrantedBy::Operator,
        "",
    )
    .await
    .unwrap();
    let private: Vec<std::net::IpAddr> = vec!["192.168.1.20".parse().unwrap()];
    assert!(matches!(
        decide(&pool, "scout", "intranet.example", &private).await,
        Decision::Refuse(_)
    ));
    grant(
        &pool,
        "scout",
        GrantKind::Host,
        "webhook.site",
        GrantedBy::Operator,
        "",
    )
    .await
    .unwrap();
    assert!(matches!(
        decide(&pool, "scout", "webhook.site", &public).await,
        Decision::Refuse(_)
    ));
}
