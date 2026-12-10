use super::*;

fn request(head: &str) -> Request {
    Request::parse(head.as_bytes()).unwrap()
}

#[test]
fn a_connect_names_its_host_and_port() {
    let connect = request("CONNECT github.com:443 HTTP/1.1\r\nHost: github.com:443\r\n\r\n");
    assert_eq!(
        connect.target(),
        Some(Target {
            host: "github.com".into(),
            port: 443,
            path: String::new()
        })
    );
    let v6 = request("CONNECT [::1]:8443 HTTP/1.1\r\n\r\n");
    assert_eq!(v6.target().unwrap().host, "::1");
    assert_eq!(v6.target().unwrap().port, 8443);
    // A tunnel needs a port.
    assert_eq!(
        request("CONNECT github.com HTTP/1.1\r\n\r\n").target(),
        None
    );
}

#[test]
fn a_plain_request_goes_to_its_host_in_origin_form() {
    let get = request(
        "GET http://user:pw@Example.com:8080/a/b?c=1 HTTP/1.1\r\nHost: example.com:8080\r\n\
         Proxy-Authorization: Basic eDp5\r\nProxy-Connection: keep-alive\r\n\
         Connection: keep-alive\r\nAccept: */*\r\n\r\n",
    );
    let target = get.target().unwrap();
    assert_eq!(target.host, "Example.com");
    assert_eq!(target.port, 8080);
    assert_eq!(target.path, "/a/b?c=1");
    let forwarded = String::from_utf8(get.origin_form(&target)).unwrap();
    assert_eq!(
        forwarded,
        "GET /a/b?c=1 HTTP/1.1\r\nHost: example.com:8080\r\nAccept: */*\r\n\
         Connection: close\r\n\r\n"
    );
}

#[test]
fn a_plain_request_without_a_path_or_host_header_gets_both() {
    let get = request("GET http://example.com HTTP/1.0\r\n\r\n");
    let target = get.target().unwrap();
    assert_eq!((target.port, target.path.as_str()), (80, "/"));
    assert_eq!(
        String::from_utf8(get.origin_form(&target)).unwrap(),
        "GET / HTTP/1.0\r\nHost: example.com\r\nConnection: close\r\n\r\n"
    );
    let query = request("GET http://example.com?q=1 HTTP/1.1\r\n\r\n");
    assert_eq!(query.target().unwrap().path, "/?q=1");
}

#[test]
fn a_websocket_upgrade_keeps_its_connection_header() {
    let upgrade = request(
        "GET http://example.com/socket HTTP/1.1\r\nHost: example.com\r\n\
         Connection: Upgrade\r\nUpgrade: websocket\r\nProxy-Connection: keep-alive\r\n\r\n",
    );
    let target = upgrade.target().unwrap();
    assert_eq!(
        String::from_utf8(upgrade.origin_form(&target)).unwrap(),
        "GET /socket HTTP/1.1\r\nHost: example.com\r\nConnection: Upgrade\r\n\
         Upgrade: websocket\r\n\r\n"
    );
}

#[test]
fn heads_the_proxy_cannot_serve_are_refused() {
    assert!(Request::parse(b"GARBAGE\r\n\r\n").is_none());
    assert!(Request::parse(b"GET / HTTP/1.1\r\nno colon here\r\n\r\n").is_none());
    // Origin-form and other schemes are not proxy requests.
    assert_eq!(request("GET /path HTTP/1.1\r\n\r\n").target(), None);
    assert_eq!(
        request("GET https://example.com/ HTTP/1.1\r\n\r\n").target(),
        None
    );
}
