use std::{net::IpAddr, num::NonZeroU32, sync::Arc};

use dashmap::DashMap;
use governor::{
    clock::DefaultClock,
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use thiserror::Error;

type IpLimiter = Arc<RateLimiter<NotKeyed, InMemoryState, DefaultClock, NoOpMiddleware>>;
type LimiterMap = DashMap<IpAddr, IpLimiter>;

#[derive(Debug, Error)]
pub enum RateLimitError {
    #[error("rate limit exceeded; retry after {retry_after_secs} seconds")]
    Exceeded { retry_after_secs: u64 },
}

/// A per-IP rate limiter backed by the GCRA algorithm (via the `governor` crate).
///
/// Each IP gets its own `RateLimiter` instance keyed in a `DashMap`.
pub struct IpRateLimiter {
    /// Permitted burst size (requests per burst window).
    quota: Quota,
    /// Map from IP address to its individual rate limiter.
    limiters: Arc<LimiterMap>,
}

impl IpRateLimiter {
    /// Create a new limiter with the given sustained `requests_per_second` and `burst` size.
    pub fn new(requests_per_second: u32, burst: u32) -> Self {
        let rps = NonZeroU32::new(requests_per_second).unwrap_or(NonZeroU32::new(1).unwrap());
        let burst = NonZeroU32::new(burst).unwrap_or(rps);
        let quota = Quota::per_second(rps).allow_burst(burst);
        Self {
            quota,
            limiters: Arc::new(DashMap::new()),
        }
    }

    /// Create a new limiter with the given sustained `requests_per_minute` and `burst` size.
    pub fn per_minute(requests_per_minute: u32, burst: u32) -> Self {
        let rpm = NonZeroU32::new(requests_per_minute).unwrap_or(NonZeroU32::new(1).unwrap());
        let burst = NonZeroU32::new(burst).unwrap_or(rpm);
        let quota = Quota::per_minute(rpm).allow_burst(burst);
        Self {
            quota,
            limiters: Arc::new(DashMap::new()),
        }
    }

    /// Check whether the given IP is within the rate limit.
    ///
    /// Returns `Ok(())` if the request is allowed, or `Err(RateLimitError::Exceeded)` if not.
    pub fn check(&self, ip: IpAddr) -> Result<(), RateLimitError> {
        let limiter = if let Some(limiter) = self.limiters.get(&ip) {
            limiter.clone()
        } else {
            self.limiters
                .entry(ip)
                .or_insert_with(|| Arc::new(RateLimiter::direct(self.quota)))
                .clone()
        };

        limiter.check().map_err(|not_until| {
            // `wait_time_from` requires the clock's native instant type.
            // `DefaultClock` is `QuantaClock`; use its `now()` as the reference.
            let wait = not_until.wait_time_from(governor::clock::Clock::now(
                &governor::clock::DefaultClock::default(),
            ));
            RateLimitError::Exceeded {
                retry_after_secs: wait.as_secs().max(1),
            }
        })
    }
}

/// Pre-configured limiters for the standard RushDino endpoints.
pub struct EndpointLimiters {
    /// Chat and run admission — burst 10, 2 req/s sustained
    pub chat: IpRateLimiter,
    /// GET /api/conversations/* — 60 req/min
    pub conversations: IpRateLimiter,
    /// POST /api/pair/start — 5 req/min, burst 5
    pub pair_start: IpRateLimiter,
    /// POST /api/pair/complete — 60 req/min, burst 10
    pub pair_complete: IpRateLimiter,
    /// POST /api/devices/register — 5 req/min, burst 5
    pub device_register: IpRateLimiter,
}

impl EndpointLimiters {
    pub fn new() -> Self {
        Self {
            chat: IpRateLimiter::new(2, 10),
            conversations: IpRateLimiter::new(60, 60),
            pair_start: IpRateLimiter::per_minute(5, 5),
            pair_complete: IpRateLimiter::per_minute(60, 10),
            device_register: IpRateLimiter::per_minute(5, 5),
        }
    }
}

impl Default for EndpointLimiters {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "rate_limit_tests.rs"]
mod tests;
