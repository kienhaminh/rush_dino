use super::*;

#[test]
fn environment_id_is_the_first_label_of_a_localhost_name() {
    assert_eq!(
        environment_id("a1b2c3d4.shop.localhost:28849").as_deref(),
        Some("a1b2c3d4")
    );
    assert_eq!(
        environment_id("A1B2C3D4.Shop.LOCALHOST").as_deref(),
        Some("a1b2c3d4")
    );
    assert_eq!(
        environment_id("a1b2c3d4.localhost").as_deref(),
        Some("a1b2c3d4")
    );
    for host in [
        "localhost:28849",
        "a1b2c3d4.example.com",
        "127.0.0.1:28849",
        ".shop.localhost",
        "a1b2c3d4.shop.localhost.evil.com",
    ] {
        assert_eq!(environment_id(host), None, "{host}");
    }
}

#[test]
fn host_header_is_read_from_the_request_head() {
    let head = b"GET / HTTP/1.1\r\nUser-Agent: x\r\nhost:  a1.p.localhost:9\r\n\r\n";
    assert_eq!(host_header(head).as_deref(), Some("a1.p.localhost:9"));
    assert_eq!(host_header(b"GET / HTTP/1.1\r\n\r\n"), None);
}
