use super::*;

#[test]
fn burst_allowed_then_blocked() {
    let limiter = IpRateLimiter::new(1, 3);
    let ip: IpAddr = "1.2.3.4".parse().unwrap();

    // First 3 requests should be allowed (burst=3)
    for _ in 0..3 {
        assert!(limiter.check(ip).is_ok());
    }
    // 4th request exceeds burst
    assert!(limiter.check(ip).is_err());
}

#[test]
fn different_ips_are_isolated() {
    let limiter = IpRateLimiter::new(1, 1);
    let ip1: IpAddr = "1.2.3.4".parse().unwrap();
    let ip2: IpAddr = "5.6.7.8".parse().unwrap();

    assert!(limiter.check(ip1).is_ok());
    assert!(limiter.check(ip1).is_err()); // ip1 exhausted
    assert!(limiter.check(ip2).is_ok()); // ip2 still fresh
}

#[test]
fn per_minute_enforces_burst() {
    let limiter = IpRateLimiter::per_minute(5, 2);
    let ip: IpAddr = "10.0.0.1".parse().unwrap();

    assert!(limiter.check(ip).is_ok());
    assert!(limiter.check(ip).is_ok());
    assert!(limiter.check(ip).is_err());
}
