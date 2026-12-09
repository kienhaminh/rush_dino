use serde_json::json;

use super::*;

#[test]
fn serve_rule_needs_the_api_port_on_https_443_without_funnel() {
    let name = "rushdino.tail1234.ts.net";
    let serving = json!({
        "TCP": {"443": {"HTTPS": true}},
        "Web": {"rushdino.tail1234.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:28847"}}}}
    });
    assert_eq!(
        serve_rule(&serving, name, 28847),
        ServeRule::Proxies { funnel: false }
    );
    // Failure cases: another port, another host, nothing served, or Funnel on.
    assert_eq!(serve_rule(&serving, name, 3000), ServeRule::Missing);
    assert_eq!(
        serve_rule(&serving, "other.tail1234.ts.net", 28847),
        ServeRule::Missing
    );
    assert_eq!(serve_rule(&json!({}), name, 28847), ServeRule::Missing);
    let mut funnel = serving.clone();
    funnel["AllowFunnel"] = json!({"rushdino.tail1234.ts.net:443": true});
    assert_eq!(
        serve_rule(&funnel, name, 28847),
        ServeRule::Proxies { funnel: true }
    );
}

#[test]
fn clock_skew_reads_http_dates() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-09T06:00:30Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        clock_skew_secs("Wed, 09 Dec 2026 06:00:00 GMT", now),
        Some(30)
    );
    assert_eq!(
        clock_skew_secs("Wed, 09 Dec 2026 06:02:30 GMT", now),
        Some(-120)
    );
    assert_eq!(clock_skew_secs("yesterday", now), None);
}
